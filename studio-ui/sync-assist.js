'use strict';
// Offline multi-camera sync (audio waveform / timecode) and music beat markers.
// Nothing on the timeline changes until the person clicks Apply, and every change is a single Undo step.
const syncAssist=(()=>{
 const M=typeof movieModel!=='undefined'?movieModel:null;
 const TOOLS={sync:'sync-cameras',beats:'beat-detect'};
 const MAX_SYNC_SOURCES=16;
 const BEAT_MARKER_RE=/^(?:Bar \d+|Beat \d+(?:\.\d+)?)$/;
 const METHOD_LABELS={
  auto:'Auto · Timecode & sound',
  waveform:'Sound waveform',
  timecode:'Timecode only',
  'timecode and waveform':'Timecode + sound',
 };

 const round1=v=>{const r=Math.round((Number(v)||0)*10)/10;return r===0?0:r;};
 const round2=v=>{const r=Math.round((Number(v)||0)*100)/100;return r===0?0:r;};
 const round3=v=>{const r=Math.round((Number(v)||0)*1000)/1000;return r===0?0:r;};
 const round6=v=>{const r=Math.round((Number(v)||0)*1e6)/1e6;return r===0?0:r;};
 const clamp=(n,lo,hi)=>Math.max(lo,Math.min(hi,n));
 const clock=s=>{const n=Math.max(0,Number(s)||0),m=Math.floor(n/60);return m+':'+(n%60).toFixed(1).padStart(4,'0');};
 const fmtSigned=(v,d=2,unit='')=>v==null?'—':(v>0?'+':'')+Number(v).toFixed(d)+(unit?' '+unit:'');
 const mediaPayload=a=>({id:a.id,grant:a.grant||'',size:a.size??null,modified:a.modified||null});
 const getAsset=(map,id)=>map instanceof Map?map.get(id):map?.[id];

 const isSyncCandidate=(c,a)=>!!c&&!!a&&!a.offline&&['video','audio'].includes(c.kind)&&['video','audio'].includes(a.kind)&&!c.detached&&c.speed!==0&&!c.reverse;
 const isAudioClip=(c,a)=>isSyncCandidate(c,a)&&Array.isArray(a.audio)&&a.audio.length>0;

 function syncCandidates(data,assetsMap,fps){
  const tracks=data?.tracks||[],clips=data?.clips||[];
  const byTrack=new Map(tracks.map((t,idx)=>[t.id,{t,idx}]));
  const out=[];
  const sorted=[...clips].sort((a,b)=>{
   const ta=byTrack.get(a.track)?.idx??0,tb=byTrack.get(b.track)?.idx??0;
   return ta!==tb?ta-tb:(a.at||0)-(b.at||0);
  });
  for(const c of sorted){
   const info=byTrack.get(c.track),a=getAsset(assetsMap,c.asset);
   if(!info||info.t.locked||info.t.nest||!isSyncCandidate(c,a))continue;
   if(out.length>=MAX_SYNC_SOURCES*2)break;
   out.push({
    key:c.id,
    clipId:c.id,
    assetId:a.id,
    trackId:info.t.id,
    trackName:info.t.name||'',
    trackRole:info.t.role||'picture',
    audioTrack:clamp(Math.trunc(Number(c.audioTrack)||0),0,63),
    name:c.name||a.name||'Clip',
    hasAudio:Array.isArray(a.audio)&&a.audio.length>0,
    at:Number(c.at)||0,
    start:fps>0?round3(Math.max(0,(Number(c.at)||0)/fps)):0,
    include:true,
   });
  }
  return out;
 }

 function audioCandidates(data,assetsMap,fps){
  return syncCandidates(data,assetsMap,fps).filter(r=>r.hasAudio);
 }

 function buildSyncRequest(refRow,camRows,assetsMap,opts={},title='Camera sync'){
  if(!refRow)throw Error('Choose a reference clip first.');
  const refAsset=getAsset(assetsMap,refRow.assetId);
  if(!refAsset||refAsset.offline)throw Error('Relink the reference clip before syncing.');
  const cams=(camRows||[]).filter(r=>r.include!==false&&r.clipId!==refRow.clipId).slice(0,MAX_SYNC_SOURCES-1);
  if(!cams.length)throw Error('Select at least one camera clip to sync.');
  const seen=new Set([refAsset.id]),sources=[mediaPayload(refAsset)];
  for(const r of cams){
   if(seen.has(r.assetId))continue;
   const a=getAsset(assetsMap,r.assetId);
   if(!a||a.offline)throw Error('Relink every included clip before syncing.');
   seen.add(a.id);sources.push(mediaPayload(a));
  }
  const method=['auto','timecode','waveform'].includes(opts.method)?opts.method:'auto';
  return {
   tool:TOOLS.sync,
   media:mediaPayload(refAsset),
   sources,
   settings:{
    title:String(title||'Camera sync').trim().slice(0,80)||'Camera sync',
    reference:{asset_id:refAsset.id,audio_track:clamp(Math.trunc(Number(refRow.audioTrack)||0),0,63)},
    cameras:cams.map(r=>({
     asset_id:r.assetId,
     audio_track:clamp(Math.trunc(Number(r.audioTrack)||0),0,63),
     name:String(r.name||'Camera').trim().slice(0,80)||'Camera',
    })),
    method,
    render:!!opts.render,
   },
  };
 }

 function buildBeatsRequest(clip,asset,opts={}){
  if(!isAudioClip(clip,asset))throw Error('Select a clip with sound first.');
  const settings={audio_track:clamp(Math.trunc(Number(clip.audioTrack)||0),0,63)};
  const minRaw=opts.min_bpm,maxRaw=opts.max_bpm;
  const minBpm=minRaw!==''&&minRaw!=null&&Number.isFinite(Number(minRaw))?round1(clamp(Number(minRaw),40,200)):null;
  const maxBpm=maxRaw!==''&&maxRaw!=null&&Number.isFinite(Number(maxRaw))?round1(clamp(Number(maxRaw),60,240)):null;
  const effMin=minBpm??50,effMax=maxBpm??210;
  if(effMax<effMin*1.5)throw Error('Maximum BPM must be at least 1.5 times the minimum BPM.');
  if(minBpm!=null&&minBpm!==50)settings.min_bpm=minBpm;
  if(maxBpm!=null&&maxBpm!==210)settings.max_bpm=maxBpm;
  if(opts.tempo!==''&&opts.tempo!=null&&Number.isFinite(Number(opts.tempo))){
   settings.tempo=round1(clamp(Number(opts.tempo),30,300));
  }
  if(Array.isArray(opts.known_beats)&&opts.known_beats.length){
   const clean=opts.known_beats.slice(0,64).map(t=>round3(Math.max(0,Number(t)||0)));
   if(clean.some((t,i)=>i>0&&t<=clean[i-1]))throw Error('Known beat times must be strictly increasing.');
   settings.known_beats=clean;
  }
  return {tool:TOOLS.beats,media:mediaPayload(asset),settings};
 }

 function stable(v){
  if(Array.isArray(v))return '['+v.map(stable).join(',')+']';
  if(v&&typeof v==='object')return '{'+Object.keys(v).sort().map(k=>JSON.stringify(k)+':'+stable(v[k])).join(',')+'}';
  return JSON.stringify(v);
 }

 const stampMatch=(src,size,mod)=>(size==null||size===src?.size)&&(!mod||String(mod)===String(src?.modified));

 function sameSyncJob(job,assetsMap,req,matchesFn){
  const match=matchesFn||stampMatch;
  if(!job||job.tool!==TOOLS.sync)return false;
  const want=req?.sources||[],have=job.sources||[];
  if(want.length!==have.length)return false;
  for(let i=0;i<want.length;i++){
   if(have[i].id!==want[i].id)return false;
   const a=getAsset(assetsMap,want[i].id);
   if(!a||!match(have[i],a.size,a.modified))return false;
  }
  return stable(job.asked||{})===stable(req?.settings||{});
 }

 function sameBeatsJob(job,asset,settings,matchesFn){
  const match=matchesFn||stampMatch;
  if(!job||job.tool!==TOOLS.beats||job.subject!==asset?.id)return false;
  if(!match(job.source,asset?.size,asset?.modified))return false;
  return stable(job.asked||{})===stable(settings||{});
 }

 function computeSyncOffsets(data,refClipId,camBindings,syncResult,fps){
  const clips=data?.clips||[];
  const refClip=clips.find(c=>c.id===refClipId);
  if(!refClip||!(fps>0))return [];
  const refSrc=Number(refClip.src)||0,refSpeed=refClip.speed??1;
  return (syncResult?.cameras||[]).map((cam,i)=>{
   const bind=camBindings?.[i];
   const clip=bind&&clips.find(c=>c.id===bind.clipId);
   const base={
    index:i,
    clipId:bind?.clipId||null,
    name:bind?.name||('Camera '+(i+1)),
    synced:!!cam.synced,
    reason:cam.reason||'',
    method:cam.method||'',
    offsetSeconds:cam.offset_seconds??null,
    driftPpm:cam.drift_ppm??null,
    speed:cam.speed??1,
    confidence:cam.confidence??null,
    residual:cam.residual||null,
    warnings:Array.isArray(cam.warnings)?cam.warnings:[],
    parts:Array.isArray(cam.parts)?cam.parts:[],
    aligned:cam.aligned||null,
    targetAt:null,
    frameDelta:null,
   };
   if(!cam.synced||!clip||cam.offset_seconds==null)return base;
   const camSrc=Number(clip.src)||0,rate=1/(Number(cam.speed)||1);
   const refTimeAtCamSrc=Number(cam.offset_seconds)+camSrc*rate;
   const targetAt=Math.round(refClip.at+(refTimeAtCamSrc-refSrc)*fps/refSpeed);
   return {...base,targetAt,frameDelta:targetAt-clip.at};
  });
 }

 function applySyncToMovie(data,refClipId,camBindings,syncResult,opts={}){
  if(!M)throw Error('Movie model unavailable.');
  const fps=M.rate(data.rate);
  const refClip=M.get(data.clips,refClipId);
  M.require(refClip,'The reference clip is no longer on the timeline.');
  const byTrack=new Map(data.tracks.map(t=>[t.id,t]));
  const computed=computeSyncOffsets(data,refClipId,camBindings,syncResult,fps);
  let syncedCount=0,skippedLocked=0,movedTracks=0;
  const targets=[];
  for(const row of computed){
   if(!row.synced||!row.clipId||row.targetAt==null)continue;
   const c=M.get(data.clips,row.clipId);
   if(!c)continue;
   if(byTrack.get(c.track)?.locked){skippedLocked++;continue;}
   targets.push({row,clip:c,at:row.targetAt});
  }
  if(!targets.length)throw Error(skippedLocked?'Unlock the synced camera tracks first.':'No synced clips are available to apply.');
  // Shift the reference and all synced clips forward together if any would start before frame 0.
  const minAt=Math.min(refClip.at,...targets.map(t=>t.at));
  const shift=minAt<0?-minAt:0;
  const movedIds=new Set();
  const moveClip=(c,newAt)=>{
   if(movedIds.has(c.id))return;
   const t=byTrack.get(c.track);
   if(t?.locked){skippedLocked++;return;}
   M.patchClip(data,c.id,{at:Math.max(0,newAt)});
   movedIds.add(c.id);
  };
  if(shift>0&&!byTrack.get(refClip.track)?.locked){
   for(const g of M.group(data,refClip.id))moveClip(g,g.at+shift);
  }
  // Ensure we don't overlap another clip on the same track after alignment.
  const syncedGroupIds=[refClip.id];
  const camTrackIds=new Set();
  if(refClip.kind==='video'&&!byTrack.get(refClip.track)?.hidden&&!refClip.hidden)camTrackIds.add(refClip.track);
  for(const item of targets){
   const c=M.get(data.clips,item.clip.id);
   if(!c)continue;
   let destAt=Math.max(0,item.at+shift);
   let destTrack=c.track;
   let nextSpeed=c.speed??1,nextN=c.n;
   if(opts.compensateDrift&&item.row.speed&&Math.abs(item.row.driftPpm||0)>=15){
    nextSpeed=clamp(Math.round(Number(item.row.speed)*1e6)/1e6,0.1,8);
    const asset=M.get(data.assets,c.asset);
    if(asset&&!asset.offline&&c.kind!=='image'){
     const maxFrames=Math.floor((asset.duration-(c.src||0))*fps/nextSpeed+0.0001);
     if(maxFrames>=1&&nextN>maxFrames)nextN=maxFrames;
    }
   }
   const collides=data.clips.some(other=>other.id!==c.id&&!movedIds.has(other.id)&&other.track===destTrack&&other.at<destAt+nextN&&M.end(other)>destAt);
   if(collides){
    const role=byTrack.get(c.track)?.role||(c.kind==='audio'?'dialogue':'picture');
    destTrack=M.placementTrack(data,role,destAt,nextN);
    byTrack.set(destTrack,M.get(data.tracks,destTrack));
    movedTracks++;
   }
   const patch={at:destAt,track:destTrack,n:nextN};
   if(opts.compensateDrift&&nextSpeed!==(c.speed??1))patch.speed=nextSpeed;
   M.patchClip(data,c.id,patch);
   movedIds.add(c.id);
   syncedGroupIds.push(c.id);
   if(c.kind==='video'&&!byTrack.get(destTrack)?.hidden&&!c.hidden)camTrackIds.add(destTrack);
   syncedCount++;
  }
  if(opts.groupSynced&&syncedGroupIds.length>1){
   const gid=refClip.group||M.uid();
   for(const id of syncedGroupIds){
    const c=M.get(data.clips,id);
    if(c&&!byTrack.get(c.track)?.locked)M.patchClip(data,id,{group:gid});
   }
  }
  let anglesEnabled=false;
  if(opts.enableAngles){
   const eligible=new Set(M.angleTracks(data).map(t=>t.id));
   const ordered=data.tracks.map(t=>t.id).filter(id=>camTrackIds.has(id)&&eligible.has(id));
   if(ordered.length>=2){
    const master=data.angles?.master&&ordered.includes(data.angles.master)?data.angles.master:ordered[0];
    const kept=(data.angles?.cuts||[]).filter(cut=>ordered.includes(cut.track));
    M.cameras(data,ordered,master,kept);
    anglesEnabled=true;
   }
  }
  M.validate(data);
  return {syncedCount,skippedLocked,shiftedFrames:shift,movedTracks,anglesEnabled};
 }

 function beatMarkersForClip(clip,beatsResult,fps,density='bars'){
  if(!clip||!beatsResult?.steady_beat||!(fps>0))return [];
  const srcStart=Number(clip.src)||0,speed=clip.speed??1;
  if(!(speed>0)||clip.reverse)return [];
  const cEnd=clip.at+clip.n;
  const toFrame=sec=>Math.round(clip.at+(sec-srcStart)*fps/speed);
  const beats=Array.isArray(beatsResult.beats)?beatsResult.beats:[];
  const downbeats=Array.isArray(beatsResult.downbeats)?beatsResult.downbeats:[];
  const seen=new Set(),out=[];
  const push=(frame,name)=>{
   if(frame<clip.at||frame>=cEnd||seen.has(frame))return;
   seen.add(frame);out.push({at:frame,name});
  };
  if(density==='bars'&&downbeats.length){
   downbeats.forEach((t,i)=>push(toFrame(t),'Bar '+(i+1)));
  }else{
   const step=density==='4beats'?4:density==='2beats'?2:1;
   for(let i=0;i<beats.length;i+=step){
    push(toFrame(beats[i]),'Beat '+(i+1));
   }
  }
  return out.sort((a,b)=>a.at-b.at);
 }

 function applyBeatsToMovie(data,clipId,beatsResult,opts={}){
  if(!M)throw Error('Movie model unavailable.');
  const fps=M.rate(data.rate),clip=M.get(data.clips,clipId);
  M.require(clip,'Select a clip with sound first.');
  const density=opts.density||'bars';
  const next=beatMarkersForClip(clip,beatsResult,fps,density);
  const cEnd=M.end(clip);
  let removedCount=0;
  let kept=(data.markers||[]).slice();
  if(opts.replaceExisting!==false){
   kept=kept.filter(m=>{
    const hit=m.at>=clip.at&&m.at<cEnd&&BEAT_MARKER_RE.test(m.name||'');
    if(hit)removedCount++;
    return !hit;
   });
  }
  const taken=new Set(kept.map(m=>m.at+'|'+m.name));
  let addedCount=0;
  for(const m of next){
   const k=m.at+'|'+m.name;
   if(taken.has(k))continue;
   kept.push({id:M.uid(),at:m.at,name:m.name});
   addedCount++;
  }
  data.markers=kept.sort((a,b)=>a.at-b.at);
  M.validate(data);
  return {addedCount,removedCount};
 }

 function clearBeatMarkers(data,clipId=null){
  if(!M)throw Error('Movie model unavailable.');
  const clip=clipId?M.get(data.clips,clipId):null;
  const lo=clip?clip.at:0,hi=clip?M.end(clip):Infinity;
  const before=(data.markers||[]).length;
  data.markers=(data.markers||[]).filter(m=>!(m.at>=lo&&m.at<hi&&BEAT_MARKER_RE.test(m.name||'')));
  M.validate(data);
  return before-data.markers.length;
 }

 function tapsToGuide(taps,attachTimes=false){
  if(!Array.isArray(taps)||taps.length<2)throw Error('Tap at least 2 beats first.');
  const sorted=taps.map(Number).filter(Number.isFinite).sort((a,b)=>a-b);
  const gaps=[];
  for(let i=1;i<sorted.length;i++){
   const g=sorted[i]-sorted[i-1];
   if(g>=0.2&&g<=2.5)gaps.push(g);
  }
  if(!gaps.length)throw Error('Tap steadily between 24 and 300 BPM.');
  const med=[...gaps].sort((a,b)=>a-b)[Math.floor(gaps.length/2)];
  const good=gaps.filter(g=>g/med>=0.65&&g/med<=1.5);
  if(!good.length)throw Error('Those taps varied too much. Tap 4 steady beats.');
  const avg=good.reduce((s,g)=>s+g,0)/good.length;
  const tempo=round1(clamp(60/avg,30,300));
  const out={tempo};
  if(attachTimes)out.known_beats=sorted.slice(0,16).map(round3);
  return out;
 }

 const model={
  TOOLS,MAX_SYNC_SOURCES,BEAT_MARKER_RE,METHOD_LABELS,
  isSyncCandidate,isAudioClip,syncCandidates,audioCandidates,
  buildSyncRequest,buildBeatsRequest,sameSyncJob,sameBeatsJob,
  computeSyncOffsets,applySyncToMovie,beatMarkersForClip,applyBeatsToMovie,
  clearBeatMarkers,tapsToGuide,
 };

 // --- Live UI panel -----------------------------------------------------------
 let T=null,ui=null,session=null;
 const task=(b,key)=>{b.dataset.task=key;return b;};
 const openJob=j=>['queued','running'].includes(j?.status);

 const savedSync={method:'auto',render:false,groupSynced:true,enableAngles:true,compensateDrift:false};
 const savedBeats={min_bpm:'',max_bpm:'',tempo:'',density:'bars',replaceExisting:true};

 function install(tools,api){T=tools;ui=api;}

 function buildAssetsMap(){
  const map=new Map();
  for(const a of ui.assets?.()||[])if(a?.id)map.set(a.id,a);
  return map;
 }

 function twoStepRemove(key,job,onDone){
  const box=ui.row();
  const sz=ui.size(job.bytes||0);
  const rest=()=>box.replaceChildren(task(ui.btn('Remove files · '+sz,'remove',()=>{
   const yes=task(ui.btn('Remove '+sz+' for good','remove',async()=>{
    await T.remove(job);onDone?.();
   },'Remove '+sz+' for good','tool-danger'),key+'-yes');
   const no=task(ui.btn('Keep','close',()=>{rest();box.querySelector('button')?.focus();},'Keep'),key+'-no');
   box.replaceChildren(yes,no);no.focus();
  },'Remove files · '+sz),key));
  rest();return box;
 }

 function metric(label,value){
  const cell=ui.el('div','sync-metric');
  cell.append(ui.el('small','',label),ui.el('strong','',value));
  return cell;
 }

 // Lightweight HTML5 Audio + WebAudio click metronome audition for beat verification.
 function makeBeatPlayer(asset,beatsResult){
  let audio=null,ctx=null,raf=0,playing=false,disposed=false,nextIdx=0,btnEl=null;
  const beats=(beatsResult?.beats||[]).slice().sort((a,b)=>a-b);
  const downSet=new Set((beatsResult?.downbeats||[]).map(t=>Math.round(t*20)));
  function click(accent){
   try{
    if(!ctx)ctx=new (globalThis.AudioContext||globalThis.webkitAudioContext)();
    if(ctx.state==='suspended')void ctx.resume();
    const t=ctx.currentTime,osc=ctx.createOscillator(),gain=ctx.createGain();
    osc.type='triangle';osc.frequency.setValueAtTime(accent?1280:880,t);
    gain.gain.setValueAtTime(0.0001,t);
    gain.gain.exponentialRampToValueAtTime(accent?0.22:0.12,t+0.004);
    gain.gain.exponentialRampToValueAtTime(0.0001,t+0.04);
    osc.connect(gain);gain.connect(ctx.destination);
    osc.start(t);osc.stop(t+0.045);
   }catch{}
  }
  function syncBtn(){
   if(!btnEl)return;
   const lbl=playing?'Stop click preview':'Play with click track';
   const sp=btnEl.querySelector('.action-label');
   if(sp)sp.textContent=lbl;
   ui.attr(btnEl,'aria-label',lbl);btnEl.title=lbl;
  }
  function stop(){
   if(raf){cancelAnimationFrame(raf);raf=0;}
   playing=false;if(audio)audio.pause();syncBtn();
  }
  function dispose(){
   disposed=true;stop();
   if(audio){audio.onended=null;audio.removeAttribute('src');audio.load();audio=null;}
   if(ctx){try{void ctx.close();}catch{}ctx=null;}
  }
  function tick(){
   if(!playing||disposed||!audio)return;
   const now=audio.currentTime||0;
   while(nextIdx<beats.length&&beats[nextIdx]<=now+0.015){
    const bt=beats[nextIdx++];
    if(bt>=now-0.05)click(downSet.has(Math.round(bt*20)));
   }
   raf=requestAnimationFrame(tick);
  }
  async function toggle(){
   if(disposed)return;
   if(playing){stop();return;}
   ui.pause?.();
   if(!audio){
    audio=ui.el('audio');audio.preload='auto';audio.src=ui.source(asset.path);
    audio.onended=stop;
   }
   audio.currentTime=0;nextIdx=0;
   try{await audio.play();playing=true;syncBtn();tick();}
   catch{stop();}
  }
  function mount(){
   btnEl=task(ui.btn('Play with click track','play',toggle,'Play with click track'),'audition-beats');
   return btnEl;
  }
  return {mount,stop,dispose,toggle};
 }

 function open(id=null,initialMode='sync'){
  if(!ui||!T)return;
  T.keep([],T.who());
  const mode=initialMode==='beats'?'beats':'sync';
  const wrap=ui.body();wrap.classList.add('tool-sheet','sync-sheet');
  const s={
   wrap,mode,movie:ui.movie(),drawn:'',
   refClipId:id||null,beatsClipId:id||null,
   syncRows:null,syncRowsRev:'',syncBindings:new Map(),
   syncUndoAt:null,beatsUndoAt:null,
   beatsDraftOverride:null,taps:[],tapStart:0,
   beatPlayer:null,
   line:null,meter:null,time:null,goFront:null,
  };
  const stopPlayer=()=>{if(s.beatPlayer){s.beatPlayer.dispose();s.beatPlayer=null;}};
  const cleanup=()=>{if(session===s)session=null;stopPlayer();};
  session=s;

  function syncList(){
   const rev=ui.movie()+'|'+ui.revision();
   if(s.syncRows&&s.syncRowsRev===rev)return s.syncRows;
   const prev=new Map((s.syncRows||[]).map(r=>[r.key,r]));
   const found=syncCandidates(ui.data(),buildAssetsMap(),ui.fps());
   s.syncRows=found.map(r=>({ ...r, include:prev.get(r.key)?.include??true }));
   s.syncRowsRev=rev;
   if(!s.refClipId||!s.syncRows.some(r=>r.clipId===s.refClipId)){
    const sel=ui.selected();
    const pick=s.syncRows.find(r=>r.clipId===sel?.id)||s.syncRows[0];
    s.refClipId=pick?.clipId||null;
   }
   return s.syncRows;
  }

  function beatClips(){
   return audioCandidates(ui.data(),buildAssetsMap(),ui.fps());
  }

  function currentSyncReq(){
   const rows=syncList();
   if(rows.length<2)return {error:'Add at least two unlocked video or audio clips on the timeline.'};
   const ref=rows.find(r=>r.clipId===s.refClipId)||rows[0];
   s.refClipId=ref.clipId;
   const cams=rows.filter(r=>r.clipId!==ref.clipId&&r.include);
   if(!cams.length)return {error:'Select at least one camera clip to sync against the reference.'};
   return {req:buildSyncRequest(ref,cams,buildAssetsMap(),savedSync,ui.data()?.title||'Camera sync'),ref,cams};
  }

  function currentBeatsReq(){
   const rows=beatClips();
   if(!rows.length)return {error:'Add an unlocked clip with sound to the timeline.'};
   if(!s.beatsClipId||!rows.some(r=>r.clipId===s.beatsClipId)){
    const sel=ui.selected();
    const pick=rows.find(r=>r.clipId===sel?.id)||rows.find(r=>r.trackRole==='music')||rows[0];
    s.beatsClipId=pick?.clipId||null;
   }
   const clip=ui.clip(s.beatsClipId),asset=clip&&ui.media(clip);
   if(!isAudioClip(clip,asset))return {error:'Select a clip with sound.'};
   const opts=s.beatsDraftOverride?{...savedBeats,...s.beatsDraftOverride}:savedBeats;
   return {req:buildBeatsRequest(clip,asset,opts),clip,asset,rows};
  }

  const findDoneSync=()=>T.byTool(TOOLS.sync).filter(j=>j.status==='done').at(-1)||null;
  const findLastSync=()=>T.byTool(TOOLS.sync).at(-1)||null;
  const findDoneBeats=payload=>payload?.req?T.of(TOOLS.beats,payload.asset.id).filter(j=>sameBeatsJob(j,payload.asset,payload.req.settings,T.matches)).findLast(j=>j.status==='done')||null:null;
  const findLastBeats=payload=>payload?.req?T.of(TOOLS.beats,payload.asset.id).filter(j=>sameBeatsJob(j,payload.asset,payload.req.settings,T.matches)).at(-1)||null:null;

  function drawBusy(toolId,subject,label,away){
   const box=ui.el('div','tool-busy');
   s.line=ui.el('p','tool-line strong');ui.attr(s.line,'role','status');
   s.meter=ui.el('progress');s.meter.max=1;ui.attr(s.meter,'aria-label',label+' progress');
   s.time=ui.el('p','tool-line');
   s.goFront=ui.btn('Show it','list',()=>{const f=T.progress(toolId,subject).front;if(f)return T.reveal(f);},'Show it');
   const busyRow=ui.row();
   if(!away)busyRow.append(task(ui.btn('Cancel','close',()=>T.stop(toolId,subject),'Cancel'),'stop'));
   busyRow.append(s.goFront);
   box.append(s.line,s.meter,s.time,busyRow,ui.el('p','tool-line small','You can close this and keep editing.'));
   wrap.append(box);
  }

  const draw=()=>{
   if(!wrap.isConnected){cleanup();return;}
   if(ui.movie()!==s.movie){cleanup();ui.close();return;}

   const activeTool=s.mode==='sync'?TOOLS.sync:TOOLS.beats;
   let syncPayload=null,syncDone=null,syncLast=null;
   let beatsPayload=null,beatsDone=null,beatsLast=null;
   if(s.mode==='sync'){
    try{syncPayload=currentSyncReq();}catch(e){syncPayload={error:String(e.message||e)};}
    syncDone=findDoneSync();syncLast=findLastSync();
   }else{
    try{beatsPayload=currentBeatsReq();}catch(e){beatsPayload={error:String(e.message||e)};}
    beatsDone=findDoneBeats(beatsPayload);beatsLast=findLastBeats(beatsPayload);
   }
   const working=s.mode==='sync'
    ?T.byTool(TOOLS.sync).some(openJob)
    :(beatsPayload?.asset?T.busy(TOOLS.beats,beatsPayload.asset.id):false);
   const activeJob=s.mode==='sync'
    ?T.byTool(TOOLS.sync).find(openJob)||null
    :(beatsPayload?.asset?T.latest(TOOLS.beats,beatsPayload.asset.id):null);
   const away=!!(activeJob&&activeJob.elsewhere&&openJob(activeJob));
   const shownJob=s.mode==='sync'?syncDone:beatsDone;

   const sig=[
    s.mode,s.refClipId||'',s.beatsClipId||'',ui.revision(),
    s.syncUndoAt===ui.revision(),s.beatsUndoAt===ui.revision(),
    working,away,shownJob?.id||'',syncLast?.id||'',syncLast?.status||'',beatsLast?.id||'',beatsLast?.status||'',
    s.mode==='sync'
     ?JSON.stringify([savedSync,(s.syncRows||[]).map(r=>[r.key,r.include])])
     :JSON.stringify([savedBeats,s.taps.length,s.beatsDraftOverride]),
    syncPayload?.error||'',beatsPayload?.error||'',
   ].join('|');

   if(s.drawn!==sig){
    const held=wrap.contains(document.activeElement)?document.activeElement:null;
    const key=held?.dataset.task,first=!s.drawn;
    s.drawn=sig;s.line=null;s.meter=null;s.time=null;s.goFront=null;
    stopPlayer();
    wrap.replaceChildren();
    const titleEl=document.querySelector('#utility[data-panel=movie-sync-assist] #panelHeader h2');
    if(titleEl)titleEl.textContent=s.mode==='beats'?'Beat markers':'Sync cameras';

    const modes=ui.el('div','movie-segments sync-modes');
    for(const [m,lbl] of [['sync','Sync cameras'],['beats','Beat markers']]){
     const b=task(ui.btn(lbl,null,()=>{
      if(s.mode===m)return;
      stopPlayer();s.mode=m;draw();
     },lbl),'mode-'+m);
     ui.attr(b,'aria-pressed',s.mode===m);
     modes.append(b);
    }
    wrap.append(modes);

    if(s.mode==='sync')drawSync(syncPayload,syncDone,syncLast,working,away);
    else drawBeats(beatsPayload,beatsDone,beatsLast,working,away);

    if(held)((key&&wrap.querySelector('[data-task="'+key+'"]'))||wrap.querySelector('button:not([hidden]):not(:disabled)'))?.focus({preventScroll:true});
    else if(first)wrap.parentElement.scrollTop=0;
   }

   if(s.line){
    const subj=s.mode==='sync'?(activeJob?.subject||''):(beatsPayload?.asset?.id||'');
    const p=away?{line:'Another Studio window is working on this.',time:'',value:null,front:null}:T.progress(activeTool,subj);
    if(s.line.textContent!==p.line)s.line.textContent=p.line;
    s.time.textContent=p.time;s.time.hidden=!p.time;
    s.goFront.hidden=!p.front;
    s.meter.hidden=p.value==null;if(p.value!=null)s.meter.value=p.value;
   }
  };

  function drawSync(payload,done,last,working,away){
   const rows=syncList();
   const form=ui.el('div','sync-form');
   if(rows.length<2){
    form.append(ui.el('p','tool-line','Add at least two unlocked video or audio clips to sync them.'));
   }else{
    const refOpts=rows.map(r=>[r.clipId,r.name]);
    form.append(ui.field('Reference',task(ui.choice('Reference clip',refOpts,s.refClipId||rows[0].clipId,v=>{s.refClipId=v;draw();}),'sync-ref')));
    const others=rows.filter(r=>r.clipId!==(s.refClipId||rows[0].clipId));
    const list=ui.el('div','sync-list');
    for(const r of others){
     const rowEl=ui.el('label','sync-pick-row');
     const cb=task(ui.el('input'),'sync-inc-'+r.key);cb.type='checkbox';cb.checked=r.include;
     cb.onchange=()=>{r.include=cb.checked;draw();};
     const meta=ui.el('span','sync-pick-meta');
     meta.append(ui.el('strong','',r.name),ui.el('small','muted',(r.trackName||'Track')+' · '+clock(r.start)));
     rowEl.append(cb,meta);list.append(rowEl);
    }
    form.append(list);
    form.append(ui.field('Method',task(ui.choice('Sync method',[
     ['auto','Auto · Timecode & sound'],
     ['waveform','Sound waveform'],
     ['timecode','Timecode only'],
    ],savedSync.method,v=>{savedSync.method=v;draw();}),'sync-method')));
    const more=ui.el('details','tool-more');more.append(ui.el('summary','','Options'));
    const renLbl=ui.el('label','tool-place'),renCb=task(ui.el('input'),'sync-render');
    renCb.type='checkbox';renCb.checked=savedSync.render;
    renCb.onchange=()=>{savedSync.render=renCb.checked;draw();};
    renLbl.append(renCb,ui.el('span','','Render drift-corrected WAV copies'));
    more.append(renLbl);form.append(more);
   }
   wrap.append(form);

   const runSync=()=>{
    const p=currentSyncReq();
    if(p.error)throw Error(p.error);
    s.syncBindings.set('pending',{refClipId:p.ref.clipId,cams:p.cams.map(r=>({clipId:r.clipId,assetId:r.assetId,name:r.name}))});
    return T.start(TOOLS.sync,p.req.media.id,p.req);
   };
   if(working){
    const running=T.byTool(TOOLS.sync).find(openJob);
    drawBusy(TOOLS.sync,running?.subject||'','Sync cameras',away);
   }else{
    const goLabel=done?'Sync again':'Sync cameras';
    const goBtn=task(ui.btn(goLabel,'video',runSync,goLabel,done?'':'commit'),'analyze-sync');
    goBtn.disabled=!!payload.error;
    const row=ui.row(goBtn);
    if(s.syncUndoAt===ui.revision())row.append(task(ui.btn('Undo','back',()=>{ui.undo();draw();},'Undo'),'undo-sync'));
    wrap.append(row);
   }

   if(!working&&last&&last!==done&&last.status!=='done'){
    const text=last.status==='cancelled'?'Cancelled. Nothing was changed.':last.error||'This did not finish.';
    const p=ui.el('p','tool-line strong',text);ui.attr(p,'role','status');wrap.append(p);
   }

   if(done&&!working){
    const r=done.result,card=ui.el('div','sync-card');
    const saved=s.syncBindings.get(done.id)||s.syncBindings.get('pending')||(()=>{
     const refId=done.asked?.reference?.asset_id;
     const refMatch=rows.find(x=>x.assetId===refId)||rows[0];
     const cams=(done.asked?.cameras||[]).map((c,i)=>({
      clipId:rows.find(x=>x.assetId===c.asset_id&&x.clipId!==refMatch?.clipId)?.clipId||null,
      assetId:c.asset_id,name:c.name||('Camera '+(i+1)),
     }));
     return {refClipId:refMatch?.clipId||null,cams};
    })();
    s.syncBindings.set(done.id,saved);

    const offsets=computeSyncOffsets(ui.data(),saved.refClipId,saved.cams,r,ui.fps());
    const hasWarn=r.refused>0||offsets.some(o=>o.warnings.length||(o.confidence!=null&&o.confidence<0.6));
    const head=ui.el('div','sync-card-head');
    head.append(ui.el('span','sync-badge'+(hasWarn?' warn':''),r.synced+' synced'+(r.refused?' · '+r.refused+' refused':'')));
    card.append(head);

    let anyDrift=false,picCount=0;
    const refClip=saved.refClipId&&ui.clip(saved.refClipId);
    if(refClip?.kind==='video')picCount++;

    for(const o of offsets){
     const camCard=ui.el('div','sync-cam-row');
     const cHead=ui.el('div','sync-cam-head');
     cHead.append(ui.el('strong','',o.name),ui.el('span','sync-badge'+(o.synced?'':' warn'),o.synced?'Matched':'Refused'));
     camCard.append(cHead);
     if(!o.synced){
      camCard.append(ui.el('p','tool-line small',o.reason||'No overlapping sound found.'));
     }else{
      const cClip=o.clipId&&ui.clip(o.clipId);
      if(cClip?.kind==='video')picCount++;
      if(o.driftPpm!=null&&Math.abs(o.driftPpm)>=15)anyDrift=true;
      const metrics=ui.el('div','sync-metrics');
      metrics.append(
       metric('Offset',fmtSigned(o.offsetSeconds,3,'s')),
       metric('Method',METHOD_LABELS[o.method]||o.method),
      );
      if(o.driftPpm!=null)metrics.append(metric('Drift',fmtSigned(o.driftPpm,1,'ppm')));
      if(o.confidence!=null)metrics.append(metric('Confidence',Math.round(o.confidence*100)+'%'));
      if(o.residual?.worst_ms!=null)metrics.append(metric('Worst error',Number(o.residual.worst_ms).toFixed(1)+' ms'));
      camCard.append(metrics);
      if(o.warnings.length){
       const ul=ui.el('ul','tool-list found');
       for(const w of o.warnings)ul.append(ui.el('li','',w));
       camCard.append(ul);
      }
      if(o.parts?.length>1&&o.clipId){
       const splitAt=o.parts[1].camera_start;
       const c=ui.clip(o.clipId);
       if(c&&splitAt>0){
        const frame=Math.round(c.at+(splitAt-(c.src||0))*ui.fps()/(c.speed??1));
        camCard.append(ui.row(task(ui.btn('Jump to break','mark',()=>ui.showAt(frame,true),'Jump to break'),'jump-break-'+o.index)));
       }
      }
      if(o.aligned?.file_index!=null&&r.files?.[o.aligned.file_index]){
       const fi=o.aligned.file_index;
       camCard.append(ui.row(task(ui.btn('Save aligned WAV','export',async()=>{
        if((await T.ask('save',{id:done.id,index:fi},T.who())).saved)toast('Saved aligned WAV');
       },'Save aligned WAV'),'save-aligned-'+o.index)));
      }
     }
     card.append(camCard);
    }

    if(r.synced>0){
     const optsBox=ui.el('div','sync-opts');
     const addOpt=(label,checked,onChange,key)=>{
      const l=ui.el('label','tool-place'),cb=task(ui.el('input'),key);
      cb.type='checkbox';cb.checked=checked;cb.onchange=()=>{onChange(cb.checked);draw();};
      l.append(cb,ui.el('span','',label));optsBox.append(l);
     };
     addOpt('Group synced clips',savedSync.groupSynced,v=>{savedSync.groupSynced=v;},'opt-group');
     if(picCount>=2)addOpt('Open Camera angles viewer',savedSync.enableAngles,v=>{savedSync.enableAngles=v;},'opt-angles');
     if(anyDrift)addOpt('Compensate clock drift via speed',savedSync.compensateDrift,v=>{savedSync.compensateDrift=v;},'opt-drift');
     card.append(optsBox);

     const actions=ui.el('div','color-actions');
     actions.append(ui.row(task(ui.btn('Apply sync to timeline','check',()=>{
      if(ui.movie()!==s.movie)throw Error('This movie changed. Open Sync cameras again.');
      let outcome=null;
      ui.edit('Sync cameras',d=>{outcome=applySyncToMovie(d,saved.refClipId,saved.cams,r,savedSync);});
      s.syncUndoAt=ui.revision();
      if(outcome.anglesEnabled&&savedSync.enableAngles)ui.showAngles?.();
      const parts=['Synced '+outcome.syncedCount+(outcome.syncedCount===1?' clip':' clips')];
      if(outcome.movedTracks)parts.push(outcome.movedTracks+' moved to open track');
      if(outcome.skippedLocked)parts.push(outcome.skippedLocked+' locked skipped');
      toast(parts.join(' · ')+' · Ctrl+Z to undo');
      draw();
     },'Apply sync to timeline','commit'),'apply-sync')));
     if(done.bytes>0)actions.append(twoStepRemove('remove-sync',done,()=>draw()));
     card.append(actions);
    }
    wrap.append(card);
   }
  }

  function drawBeats(payload,done,last,working,away){
   const rows=beatClips();
   const form=ui.el('div','sync-form');
   if(!rows.length){
    form.append(ui.el('p','tool-line','Add an unlocked clip with sound to detect beats.'));
   }else{
    form.append(ui.field('Clip',task(ui.choice('Clip for beats',rows.map(r=>[r.clipId,r.name]),s.beatsClipId||rows[0].clipId,v=>{
     s.beatsClipId=v;s.beatsDraftOverride=null;s.taps=[];s.tapStart=0;draw();
    }),'beats-clip')));
    const more=ui.el('details','tool-more');more.append(ui.el('summary','','Options'));
    const minIn=ui.el('input');minIn.type='number';minIn.min='40';minIn.max='200';minIn.placeholder='50';minIn.value=savedBeats.min_bpm;
    minIn.onchange=()=>{savedBeats.min_bpm=minIn.value;draw();};
    const maxIn=ui.el('input');maxIn.type='number';maxIn.min='60';maxIn.max='240';maxIn.placeholder='210';maxIn.value=savedBeats.max_bpm;
    maxIn.onchange=()=>{savedBeats.max_bpm=maxIn.value;draw();};
    const tempoIn=ui.el('input');tempoIn.type='number';tempoIn.min='30';tempoIn.max='300';tempoIn.placeholder='Auto';tempoIn.value=savedBeats.tempo;
    tempoIn.onchange=()=>{savedBeats.tempo=tempoIn.value;s.beatsDraftOverride=null;draw();};
    const tapRow=ui.row(
     task(ui.btn('Tap beat'+(s.taps.length?' ('+s.taps.length+')':''),'music',()=>{
      const now=performance.now()/1000;
      if(!s.taps.length||now-s.tapStart-s.taps.at(-1)>2.8){s.taps=[0];s.tapStart=now;}
      else s.taps.push(round3(now-s.tapStart));
      if(s.taps.length>=2){
       try{const g=tapsToGuide(s.taps,false);savedBeats.tempo=String(g.tempo);s.beatsDraftOverride=null;}catch{}
      }
      draw();
     },'Tap beat'+(s.taps.length?' ('+s.taps.length+')':'')),'tap-beat'),
     ...(s.taps.length?[task(ui.btn('Clear taps','close',()=>{s.taps=[];s.tapStart=0;draw();},'Clear taps'),'clear-taps')]:[]),
    );
    more.append(ui.field('Min BPM',minIn),ui.field('Max BPM',maxIn),ui.field('Guided BPM',tempoIn),tapRow);
    if(savedBeats.tempo||s.taps.length)more.open=true;
    form.append(more);
   }
   wrap.append(form);

   const runBeats=()=>{
    const p=currentBeatsReq();
    if(p.error)throw Error(p.error);
    return T.start(TOOLS.beats,p.asset.id,p.req);
   };
   if(working){
    drawBusy(TOOLS.beats,payload?.asset?.id||'','Find beats',away);
   }else{
    const goLabel=done?'Find again':'Find beats';
    const goBtn=task(ui.btn(goLabel,'music',runBeats,goLabel,done?'':'commit'),'analyze-beats');
    goBtn.disabled=!!payload.error;
    const row=ui.row(goBtn);
    if(s.beatsUndoAt===ui.revision())row.append(task(ui.btn('Undo','back',()=>{ui.undo();draw();},'Undo'),'undo-beats'));
    wrap.append(row);
   }

   if(!working&&last&&last!==done&&last.status!=='done'){
    const text=last.status==='cancelled'?'Cancelled. Nothing was changed.':last.error||'This did not finish.';
    const p=ui.el('p','tool-line strong',text);ui.attr(p,'role','status');wrap.append(p);
   }

   if(done&&!working){
    const r=done.result,card=ui.el('div','sync-card');
    if(!r.steady_beat){
     const head=ui.el('div','sync-card-head');
     head.append(ui.el('span','sync-badge warn','No steady beat'));
     card.append(head,ui.el('p','tool-line small',r.reason||'No steady beat was found.'));
     card.append(ui.el('p','tool-line small','Tip: open Options and use Tap beat or enter a guided BPM.'));
    }else{
     const head=ui.el('div','sync-card-head');
     head.append(ui.el('span','sync-bpm',Number(r.bpm||0).toFixed(1)+' BPM'));
     if(r.confidence!=null)head.append(ui.el('span','sync-badge',Math.round(r.confidence*100)+'% sure'));
     else if(r.guided)head.append(ui.el('span','sync-badge','Guided'));
     card.append(head);

     const sec=r.sections?.[0];
     const metrics=ui.el('div','sync-metrics');
     metrics.append(
      metric('Beats',String(r.beats?.length||0)),
      metric('Steady span',clock(r.steady_seconds||0)),
     );
     if(sec?.beats_per_bar)metrics.append(metric('Meter',sec.beats_per_bar+' beats / bar'));
     if(sec?.bpm_low!=null&&sec?.bpm_high!=null&&sec.bpm_high-sec.bpm_low>=0.5){
      metrics.append(metric('Range',Number(sec.bpm_low).toFixed(1)+'–'+Number(sec.bpm_high).toFixed(1)+' BPM'));
     }
     card.append(metrics);

     const rivals=(sec?.also_possible||[]).filter(a=>a.bpm&&a.evidence>0.15).slice(0,4);
     if(rivals.length){
      const rRow=ui.el('div','sync-rivals');
      rRow.append(ui.el('span','tool-line small','Try another count:'));
      const chips=ui.el('div','sync-rival-chips');
      rivals.forEach((rv,i)=>{
       const lbl=Number(rv.bpm).toFixed(1)+' BPM';
       chips.append(task(ui.btn(lbl,null,()=>{
        savedBeats.tempo=String(round1(rv.bpm));
        s.beatsDraftOverride=rv.first_beat!=null?{tempo:round1(rv.bpm),known_beats:[round3(rv.first_beat)]}:{tempo:round1(rv.bpm)};
        const p=currentBeatsReq();
        if(!p.error)return T.start(TOOLS.beats,p.asset.id,p.req);
       },lbl,'sync-chip'),'rival-'+i));
      });
      rRow.append(chips);card.append(rRow);
     }

     if(payload?.asset?.path){
      s.beatPlayer=makeBeatPlayer(payload.asset,r);
      card.append(ui.row(s.beatPlayer.mount()));
     }

     const densityOpts=[
      ['bars',r.downbeats?.length?'Downbeats (bars)':'Downbeats (none detected)'],
      ['beats','Every beat'],
      ['2beats','Every 2 beats'],
      ['4beats','Every 4 beats'],
     ];
     if(savedBeats.density==='bars'&&!r.downbeats?.length)savedBeats.density='beats';
     form.append(ui.field('Markers',task(ui.choice('Marker density',densityOpts,savedBeats.density,v=>{savedBeats.density=v;draw();}),'beats-density')));
     const preview=payload?.clip?beatMarkersForClip(payload.clip,r,ui.fps(),savedBeats.density):[];
     card.append(ui.el('p','tool-line small',preview.length+' marker'+(preview.length===1?'':'s')+' inside this clip'));

     const repLbl=ui.el('label','tool-place'),repCb=task(ui.el('input'),'beats-replace');
     repCb.type='checkbox';repCb.checked=savedBeats.replaceExisting;
     repCb.onchange=()=>{savedBeats.replaceExisting=repCb.checked;draw();};
     repLbl.append(repCb,ui.el('span','','Replace existing beat markers'));
     card.append(repLbl);

     const hasExisting=(ui.data()?.markers||[]).some(m=>BEAT_MARKER_RE.test(m.name||''));
     const actions=ui.el('div','color-actions');
     const applyBtn=task(ui.btn('Add beat markers','mark',()=>{
      if(ui.movie()!==s.movie)throw Error('This movie changed. Open Beat markers again.');
      let outcome=null;
      ui.edit('Add beat markers',d=>{outcome=applyBeatsToMovie(d,s.beatsClipId,r,savedBeats);});
      s.beatsUndoAt=ui.revision();
      toast('Added '+outcome.addedCount+' beat marker'+(outcome.addedCount===1?'':'s')+' · Ctrl+Z to undo');
      draw();
     },'Add beat markers','commit'),'apply-beats');
     applyBtn.disabled=!preview.length;
     const aRow=ui.row(applyBtn);
     if(hasExisting){
      aRow.append(task(ui.btn('Clear beat markers','remove',()=>{
       let count=0;
       ui.edit('Clear beat markers',d=>{count=clearBeatMarkers(d,s.beatsClipId);});
       s.beatsUndoAt=ui.revision();
       toast('Removed '+count+' beat marker'+(count===1?'':'s'));
       draw();
      },'Clear beat markers'),'clear-beats'));
     }
     actions.append(aRow);card.append(actions);
    }
    wrap.append(card);
   }
  }

  s.draw=draw;
  ui.panel('sync-assist',mode==='beats'?'Beat markers':'Sync cameras',wrap,cleanup);
  draw();
  T.look().then(()=>{if(session===s)draw();}).catch(()=>{});
 }

 function openHere(mode='sync'){
  if(mode==='sync'){
   const sel=ui.selected();
   return open(sel?.id||null,'sync');
  }
  const list=[ui.selected(),...ui.under()].filter(Boolean);
  const c=list.find(x=>isAudioClip(x,ui.media(x)));
  if(c)ui.select(c.id);
  return open(c?.id||null,'beats');
 }

 const shows=(subject,tool)=>!!(session?.wrap.isConnected&&(tool===TOOLS.sync?session.mode==='sync':session.mode==='beats'&&(!subject||session.beatsClipId&&ui.clip(session.beatsClipId)?.asset===subject)));
 const draw=()=>{session?.draw?.();};
 const edited=()=>{session?.draw?.();};
 const reset=()=>{if(session){session.beatPlayer?.dispose();session=null;}};
 const keys=()=>false;

 return {install,open,openHere,shows,draw,edited,reset,keys,model};
})();
if(typeof module!=='undefined'&&module.exports)module.exports=syncAssist;
