'use strict';
// Offline voice cleanup (noise, hum, echo) with loudness-matched Before / After /
// Taken-out audition, plus a multi-track Mix Assistant. Nothing on the timeline
// changes until the person clicks Apply, and every change is a single Undo step.
const voiceAssist=(()=>{
 const M=typeof movieModel!=='undefined'?movieModel:null;
 const TOOLS={cleanup:'voice-cleanup',mix:'voice-mix'};
 const MAX_MIX_TRACKS=16;
 const ROLE_LABELS={voice:'Voice',music:'Music',effects:'Effects'};
 const CHANNEL_LABELS={both:'Both channels',left:'Left → center',right:'Right → center',mixed:'Summed to center'};
 const PLACE_LABELS={tone:'Tone',pulse:'Pulse',change:'Change',whole:'Whole clip'};
 const VERDICT_LABELS={
  bypassed:'Bypassed',
  'nothing found':'Nothing found',
  'not cleaned':'Not cleaned',
  cleaned:'Ready to listen',
  'possible loss':'Possible loss',
 };
 const TARGET_PRESETS=[
  [-16,'−16 LUFS · Podcast'],
  [-14,'−14 LUFS · Streaming'],
  [-23,'−23 LUFS · Broadcast'],
 ];

 const round2=v=>{const r=Math.round((Number(v)||0)*100)/100;return r===0?0:r;};
 const round3=v=>{const r=Math.round((Number(v)||0)*1000)/1000;return r===0?0:r;};
 const clamp=(n,lo,hi)=>Math.max(lo,Math.min(hi,n));
 const fmtDb=v=>v==null?'—':(v>0?'+':'')+Number(v).toFixed(1)+' dB';
 const fmtLufs=v=>v==null?'—':Number(v).toFixed(1)+' LUFS';
 const clock=s=>{const n=Math.max(0,Number(s)||0),m=Math.floor(n/60);return m+':'+(n%60).toFixed(1).padStart(4,'0');};
 const mediaPayload=a=>({id:a.id,grant:a.grant||'',size:a.size??null,modified:a.modified||null});

 const isAudioAsset=a=>!!a&&!a.offline&&Array.isArray(a.audio)&&a.audio.length>0&&['audio','video'].includes(a.kind);
 const isAudioClip=(c,a)=>!!c&&['audio','video'].includes(c.kind)&&isAudioAsset(a)&&!c.detached&&c.speed!==0&&!c.reverse;

 function defaultMixRole(trackRole){
  if(trackRole==='music')return 'music';
  if(trackRole==='sound')return 'effects';
  return 'voice';
 }

 // Exact linear-pan equivalent of media-voice's balance_db (positive = right louder).
 function balanceDbToPan(balanceDb){
  const db=Number(balanceDb)||0;
  if(Math.abs(db)<0.05)return 0;
  if(db>0)return round2(clamp(1-Math.pow(10,-db/20),-1,1));
  return round2(clamp(-(1-Math.pow(10,db/20)),-1,1));
 }

 // Audible timeline clips eligible for the Mix Assistant (respects mute and solo).
 function mixCandidates(data,assetsMap,fps){
  const tracks=data?.tracks||[],clips=data?.clips||[];
  const byTrack=new Map(tracks.map(t=>[t.id,t]));
  const solo=tracks.some(t=>t.solo);
  const getAsset=id=>assetsMap instanceof Map?assetsMap.get(id):assetsMap?.[id];
  const out=[];
  let hasTrimOrRetime=false;
  const sorted=[...clips].sort((a,b)=>(a.at||0)-(b.at||0));
  for(const c of sorted){
   const t=byTrack.get(c.track),a=getAsset(c.asset);
   if(!t||!isAudioClip(c,a)||c.mute||t.mute||(solo&&!t.solo))continue;
   if(out.length>=MAX_MIX_TRACKS)break;
   const src=Number(c.src)||0,speed=c.speed??1;
   if(src>0.05||Math.abs(speed-1)>0.001||c.reverse)hasTrimOrRetime=true;
   const start=fps>0?round3(Math.max(0,(Number(c.at)||0)/fps)):0;
   out.push({
    key:c.id,
    clipId:c.id,
    assetId:a.id,
    audioTrack:c.audioTrack||0,
    trackId:t.id,
    trackName:t.name||'',
    name:c.name||a.name||'Clip',
    role:defaultMixRole(t.role),
    start,
    include:true,
    trimmed:src>0.05||Math.abs(speed-1)>0.001||!!c.reverse,
   });
  }
  return {candidates:out,hasTrimOrRetime};
 }

 function roomToneFromRange(clip,asset,range,fps){
  if(!clip||!asset||!range||!(fps>0))return null;
  const [lo,hi]=range,speed=clip.speed??1;
  if(!(speed>0)||clip.reverse)return null;
  const cEnd=(clip.at||0)+(clip.n||0);
  const f0=Math.max(clip.at||0,lo),f1=Math.min(cEnd,hi);
  if(!(f1>f0))return null;
  const srcStart=(Number(clip.src)||0)+(f0-(clip.at||0))*speed/fps;
  const srcEnd=(Number(clip.src)||0)+(f1-(clip.at||0))*speed/fps;
  const dur=Number(asset.duration)||0;
  const start=round2(Math.max(0,srcStart));
  const end=round2(dur>0?Math.min(dur,srcEnd):srcEnd);
  if(end-start<0.2)return null;
  return {start,end};
 }

 function roomToneAroundPlayhead(clip,asset,frame,fps,span=0.6){
  if(!clip||!asset||!(fps>0))return null;
  const speed=clip.speed??1;
  if(!(speed>0)||clip.reverse)return null;
  const cEnd=(clip.at||0)+(clip.n||0);
  const f=clamp(Number(frame)||0,clip.at||0,Math.max(clip.at||0,cEnd-1));
  const center=(Number(clip.src)||0)+(f-(clip.at||0))*speed/fps;
  const dur=Number(asset.duration)||0;
  const half=Math.max(0.1,Number(span)/2);
  let start=Math.max(0,center-half),end=start+span;
  if(dur>0&&end>dur){end=dur;start=Math.max(0,end-span);}
  start=round2(start);end=round2(end);
  if(end-start<0.2)return null;
  return {start,end};
 }

 function buildCleanupRequest(clip,asset,opts={}){
  if(!isAudioAsset(asset)||!clip)throw Error('Select a clip with sound first.');
  const settings={
   audio_track:clamp(Math.trunc(Number(clip.audioTrack)||0),0,63),
   amount:round2(clamp(opts.amount??0.6,0,1)),
   removed:!!opts.removed,
  };
  for(const k of ['noise','hum','echo']){
   if(opts[k]!=null&&opts[k]!=='auto'&&Number.isFinite(Number(opts[k]))){
    settings[k]=round2(clamp(Number(opts[k]),0,1));
   }
  }
  if(opts.echo_decay!=null&&opts.echo_decay!==''&&Number.isFinite(Number(opts.echo_decay))){
   settings.echo_decay=round2(clamp(Number(opts.echo_decay),0.1,5));
  }
  if(opts.room_tone&&Number.isFinite(opts.room_tone.start)&&Number.isFinite(opts.room_tone.end)){
   const start=round2(Math.max(0,opts.room_tone.start));
   const end=round2(opts.room_tone.end);
   if(end-start<0.2-1e-6)throw Error('Mark at least 0.2 seconds of room tone.');
   settings.room_tone={start,end};
  }
  return {tool:TOOLS.cleanup,media:mediaPayload(asset),settings};
 }

 function collectSources(tracks,assetsMap){
  const getAsset=id=>assetsMap instanceof Map?assetsMap.get(id):assetsMap?.[id];
  const seen=new Set(),sources=[];
  for(const t of tracks){
   if(seen.has(t.assetId))continue;
   const a=getAsset(t.assetId);
   if(!isAudioAsset(a))throw Error('Relink every included clip before mixing.');
   seen.add(t.assetId);
   sources.push(mediaPayload(a));
  }
  if(!sources.length)throw Error('Select at least one track with sound to mix.');
  return sources;
 }

 function buildMixRequest(tracks,assetsMap,opts={},title='Movie mix'){
  const chosen=(tracks||[]).filter(t=>t.include!==false).slice(0,MAX_MIX_TRACKS);
  if(!chosen.length)throw Error('Select at least one track with sound to mix.');
  const sources=collectSources(chosen,assetsMap);
  const settings={
   title:String(title||'Movie mix').slice(0,80),
   stems:!!opts.stems,
   tracks:chosen.map(t=>({
    asset_id:t.assetId,
    role:['voice','music','effects'].includes(t.role)?t.role:'voice',
    name:String(t.name||'Track').trim().slice(0,100)||'Track',
    audio_track:clamp(Math.trunc(Number(t.audioTrack)||0),0,63),
    start:round3(Math.max(0,Number(t.start)||0)),
   })),
   voice_lead_db:round2(clamp(opts.voice_lead_db??15,3,30)),
   music_rest_db:round2(clamp(opts.music_rest_db??8,0,30)),
   ducking:opts.ducking!==false,
   eq:opts.eq!==false,
   target_lufs:round2(clamp(opts.target_lufs??-16,-31,-9)),
   true_peak:round2(clamp(opts.true_peak??-1.5,-9,-0.5)),
  };
  return {tool:TOOLS.mix,media:sources[0],sources,settings};
 }

 function buildEditedMixRequest(plan,trackBindings,assetsMap,opts={},title='Movie mix'){
  if(!plan?.tracks?.length||!trackBindings?.length)throw Error('Analyze a mix before re-rendering.');
  if(plan.tracks.length!==trackBindings.length)throw Error('The mix tracks changed. Analyze again.');
  const tracks=plan.tracks.map((t,i)=>{
   const bind=trackBindings[i];
   if(!bind?.assetId)throw Error('A track source is missing. Analyze again.');
   return {
    asset_id:bind.assetId,
    name:String(t.name||bind.name||'Track').trim().slice(0,100)||'Track',
    role:['voice','music','effects'].includes(t.role)?t.role:'voice',
    audio_track:clamp(Math.trunc(Number(t.audio_track)||0),0,63),
    start:round3(Math.max(0,Number(t.start)||0)),
    mute:!!t.mute,
    gain_db:round2(clamp(Number(t.gain_db)||0,-60,30)),
    balance_db:round2(clamp(Number(t.balance_db)||0,-24,24)),
    channels:['both','left','right','mixed'].includes(t.channels)?t.channels:'both',
    eq:Array.isArray(t.eq)?t.eq:[],
    duck:t.duck||null,
   };
  });
  if(tracks.every(t=>t.mute))throw Error('Every track is muted, so there is nothing to mix.');
  const sources=collectSources(trackBindings,assetsMap);
  const settings={
   title:String(title||'Movie mix').slice(0,80),
   stems:!!opts.stems,
   settings:{
    version:1,
    tracks,
    speech:Array.isArray(plan.speech)?plan.speech:[],
    master:{
     target_lufs:round2(clamp(Number(plan.master?.target_lufs??-16),-31,-9)),
     true_peak:round2(clamp(Number(plan.master?.true_peak??-1.5),-9,-0.5)),
     gain_db:plan.master?.gain_db==null?null:round2(clamp(Number(plan.master.gain_db),-60,40)),
    },
   },
  };
  return {tool:TOOLS.mix,media:sources[0],sources,settings};
 }

 function stable(v){
  if(Array.isArray(v))return '['+v.map(stable).join(',')+']';
  if(v&&typeof v==='object')return '{'+Object.keys(v).sort().map(k=>JSON.stringify(k)+':'+stable(v[k])).join(',')+'}';
  return JSON.stringify(v);
 }

 function sameCleanupJob(job,asset,settings,matchesFn){
  const match=matchesFn||((src,size,mod)=>(size==null||size===src?.size)&&(!mod||String(mod)===String(src?.modified)));
  if(!job||job.tool!==TOOLS.cleanup||job.subject!==asset?.id)return false;
  if(!match(job.source,asset?.size,asset?.modified))return false;
  return stable(job.asked||{})===stable(settings||{});
 }

 function sameMixJob(job,assetsMap,req,matchesFn){
  const match=matchesFn||((src,size,mod)=>(size==null||size===src?.size)&&(!mod||String(mod)===String(src?.modified)));
  const getAsset=id=>assetsMap instanceof Map?assetsMap.get(id):assetsMap?.[id];
  if(!job||job.tool!==TOOLS.mix)return false;
  const want=req?.sources||[],have=job.sources||[];
  if(want.length!==have.length)return false;
  for(let i=0;i<want.length;i++){
   if(have[i].id!==want[i].id)return false;
   const a=getAsset(want[i].id);
   if(!a||!match(have[i],a.size,a.modified))return false;
  }
  return stable(job.asked||{})===stable(req?.settings||{});
 }

 function fileIndexByRole(job,role){
  const list=job?.result?.files;
  if(!Array.isArray(list))return -1;
  return list.findIndex(f=>f.role===role);
 }

 // Replace the audio stream of a clip with the cleaned WAV in one pure mutation.
 // Video clips detach their sound to a linked dialogue track so the picture stays intact.
 function applyCleanupToMovie(data,clipId,cleanedAsset,label='Voice'){
  if(!M)throw Error('Movie model unavailable.');
  const clip=M.get(data.clips,clipId);
  M.require(clip,'Select a clip on the timeline first.');
  M.require(cleanedAsset&&cleanedAsset.path&&!cleanedAsset.offline,'The cleaned audio file could not be opened.');
  let target=data.assets.find(a=>a.path===cleanedAsset.path&&a.size===cleanedAsset.size&&String(a.modified)===String(cleanedAsset.modified));
  if(!target){
   target={...cleanedAsset,name:(label||'Voice')+' · Cleaned'};
   data.assets.push(target);
  }
  const patch={asset:target.id,audioTrack:0,speech:false};
  let outId=clip.id;
  if(clip.kind==='audio'){
   M.patchClip(data,clip.id,patch);
  }else if(clip.kind==='video'&&clip.detached){
   const detached=M.get(data.clips,clip.detached);
   M.require(detached,'The linked sound clip could not be found.');
   M.patchClip(data,detached.id,patch);
   outId=detached.id;
  }else if(clip.kind==='video'){
   const trackId=M.placementTrack(data,'dialogue',clip.at,clip.n);
   const link=clip.group||M.uid();
   const newId=M.uid();
   M.patchClip(data,clip.id,{mute:true,detached:newId,group:link});
   const audioClip={
    id:newId,
    kind:'audio',
    track:trackId,
    group:link,
    asset:target.id,
    audioTrack:0,
    at:clip.at,
    n:clip.n,
    src:clip.src||0,
    speed:clip.speed??1,
    reverse:!!clip.reverse,
    gain:clip.gain||0,
    pan:clip.pan||0,
    mute:false,
    hidden:false,
    speech:false,
    name:M.clean((label||'Voice')+' · Cleaned',120),
   };
   if(clip.audioIn!=null)audioClip.audioIn=clip.audioIn;
   if(clip.audioOut!=null)audioClip.audioOut=clip.audioOut;
   if(clip.fadeIn!=null&&clip.audioIn==null)audioClip.audioIn=clip.fadeIn;
   if(clip.fadeOut!=null&&clip.audioOut==null)audioClip.audioOut=clip.fadeOut;
   if(clip.keys?.gain?.length)audioClip.keys={gain:structuredClone(clip.keys.gain)};
   M.insert(data,audioClip);
   outId=newId;
  }else{
   throw Error('Select an audio or video clip.');
  }
  M.validate(data);
  return outId;
 }

 // Map mix assistant track gains, pan, mute, ducking and limiter onto timeline clips.
 // EQ, channel centering and exact LUFS mastering require the rendered mix WAV.
 function applyMixToMovie(data,clipBindings,mixResult){
  if(!M)throw Error('Movie model unavailable.');
  const tracks=mixResult?.settings?.tracks||[];
  const byTrack=new Map(data.tracks.map(t=>[t.id,t]));
  let appliedCount=0,skippedLocked=0,hasEqOrCentering=false,anyDuck=false;
  for(let i=0;i<tracks.length;i++){
   const t=tracks[i],bind=clipBindings?.[i];
   if(!bind?.clipId)continue;
   if((t.eq?.length||0)>0||(t.channels&&t.channels!=='both'))hasEqOrCentering=true;
   if(t.duck&&Number(t.duck.depth_db)>=1)anyDuck=true;
   const c=M.get(data.clips,bind.clipId);
   if(!c)continue;
   if(byTrack.get(c.track)?.locked){skippedLocked++;continue;}
   const gain=Math.round(clamp(Number(t.gain_db)||0,-60,18)*4)/4;
   const pan=balanceDbToPan(t.balance_db);
   M.patchClip(data,c.id,{gain,pan,mute:!!t.mute});
   appliedCount++;
  }
  if(anyDuck)data.duck=true;
  data.limiter=true;
  M.validate(data);
  return {
   appliedCount,
   skippedLocked,
   hasEqOrCentering,
   targetLufs:mixResult?.settings?.master?.target_lufs??null,
  };
 }

 const model={
  TOOLS,MAX_MIX_TRACKS,ROLE_LABELS,CHANNEL_LABELS,
  isAudioAsset,isAudioClip,defaultMixRole,balanceDbToPan,mixCandidates,
  roomToneFromRange,roomToneAroundPlayhead,buildCleanupRequest,buildMixRequest,
  buildEditedMixRequest,sameCleanupJob,sameMixJob,fileIndexByRole,
  applyCleanupToMovie,applyMixToMovie,
 };

 // --- Live UI panel -----------------------------------------------------------
 let T=null,ui=null,session=null;
 const task=(b,key)=>{b.dataset.task=key;return b;};
 const openJob=j=>['queued','running'].includes(j?.status);

 const savedClean={amount:0.6,noise:'auto',hum:'auto',echo:'auto',echo_decay:'',room_tone:null,removed:false};
 const savedMix={target_lufs:-16,voice_lead_db:15,music_rest_db:8,true_peak:-1.5,ducking:true,eq:true,stems:false};

 function install(tools,api){T=tools;ui=api;}

 function buildAssetsMap(){
  const map=new Map();
  for(const a of ui.assets?.()||[])if(a?.id)map.set(a.id,a);
  return map;
 }

 // Lightweight multi-channel synced HTML5 Audio audition deck.
 function makeDeck(jobId,channels,places=null,onStop=null){
  const entries=new Map();
  let active=channels[0]?.role||'',playing=false,dur=0,cur=0,raf=0,disposed=false,selectedPlace=0;
  let root=null,playBtn=null,seek=null,timeEl=null,reasonEl=null;
  const chBtns=new Map(),placeBtns=[];

  function stopRaf(){if(raf){cancelAnimationFrame(raf);raf=0;}}
  function pauseAll(){
   stopRaf();playing=false;
   for(const e of entries.values())e.el?.pause();
   syncPlayBtn();
  }
  function dispose(){
   disposed=true;pauseAll();
   for(const e of entries.values()){
    if(e.el){
     e.el.onloadedmetadata=e.el.onended=e.el.onerror=null;
     e.el.removeAttribute('src');e.el.load();
    }
   }
   entries.clear();
  }
  async function ensure(role){
   let e=entries.get(role);
   if(e)return e;
   const ch=channels.find(c=>c.role===role);
   if(!ch||ch.index<0)return null;
   e={el:null,ready:null,error:''};
   entries.set(role,e);
   e.ready=(async()=>{
    const res=await T.ask('look',{id:jobId,index:ch.index},T.who());
    if(disposed)return null;
    const audio=ui.el('audio');
    audio.preload='auto';
    audio.src=ui.source(res.path);
    await new Promise((resolve,reject)=>{
     const ok=()=>{cleanupEv();resolve();};
     const bad=()=>{cleanupEv();reject(Error('Could not load audition audio.'));};
     const cleanupEv=()=>{audio.removeEventListener('loadedmetadata',ok);audio.removeEventListener('error',bad);};
     if(audio.readyState>=1)return resolve();
     audio.addEventListener('loadedmetadata',ok,{once:true});
     audio.addEventListener('error',bad,{once:true});
    });
    if(disposed){audio.removeAttribute('src');audio.load();return null;}
    audio.onended=()=>{if(active===role){pauseAll();cur=0;syncClock();}};
    audio.onerror=()=>{if(active===role){pauseAll();e.error='Playback failed.';}};
    e.el=audio;
    if(Number.isFinite(audio.duration)&&audio.duration>dur){
     dur=audio.duration;
     if(seek)seek.max=String(dur||1);
     syncClock();
    }
    return audio;
   })().catch(err=>{e.error=String(err?.message||err);if(reasonEl)reasonEl.textContent=e.error;return null;});
   return e;
  }
  function syncPlayBtn(){
   if(!playBtn)return;
   const label=playing?'Pause':'Play';
   const span=playBtn.querySelector('.action-label');
   if(span)span.textContent=label;
   ui.attr(playBtn,'aria-label',label+' audition');
   playBtn.title=label;
  }
  function syncClock(){
   if(timeEl)timeEl.textContent=clock(cur)+' / '+clock(dur);
   if(seek)seek.value=String(clamp(cur,0,dur||1));
  }
  function tick(){
   if(!playing||disposed)return;
   const el=entries.get(active)?.el;
   if(el){cur=el.currentTime||0;syncClock();}
   raf=requestAnimationFrame(tick);
  }
  async function selectChannel(role){
   if(disposed||role===active)return;
   const prev=entries.get(active)?.el;
   const wasPlaying=playing;
   if(prev){cur=prev.currentTime||cur;prev.pause();}
   stopRaf();
   active=role;
   for(const [k,b] of chBtns)ui.attr(b,'aria-pressed',k===active);
   const e=await ensure(role);
   if(disposed||active!==role)return;
   if(!e?.el)return;
   e.el.currentTime=clamp(cur,0,Math.max(0,(e.el.duration||cur)-0.01));
   if(wasPlaying){
    try{await e.el.play();playing=true;syncPlayBtn();tick();}
    catch{playing=false;syncPlayBtn();}
   }
  }
  async function togglePlay(){
   if(disposed)return;
   if(playing){pauseAll();return;}
   ui.pause?.();
   onStop?.();
   const e=await ensure(active);
   if(disposed||!e?.el)return;
   e.el.currentTime=clamp(cur,0,Math.max(0,(e.el.duration||cur)-0.01));
   try{await e.el.play();playing=true;syncPlayBtn();tick();}
   catch{playing=false;syncPlayBtn();}
  }
  async function jump(sec){
   cur=clamp(Number(sec)||0,0,dur||Number(sec)||0);
   syncClock();
   const e=await ensure(active);
   if(disposed||!e?.el)return;
   e.el.currentTime=clamp(cur,0,Math.max(0,(e.el.duration||cur)-0.01));
  }
  function mount(){
   root=ui.el('div','voice-audition');
   const bar=ui.el('div','voice-audition-bar');
   const seg=ui.el('div','movie-segments voice-channels');
   seg.style.gridTemplateColumns='repeat('+Math.max(1,channels.length)+',minmax(0,1fr))';
   for(const ch of channels){
    const b=task(ui.btn(ch.label,null,()=>selectChannel(ch.role),ch.label),'audition-'+ch.role);
    ui.attr(b,'aria-pressed',ch.role===active);
    chBtns.set(ch.role,b);seg.append(b);
   }
   bar.append(seg);
   const transport=ui.el('div','voice-transport');
   playBtn=task(ui.btn('Play audition','play',togglePlay,'Play'),'audition-play');
   seek=ui.el('input');seek.type='range';seek.min='0';seek.max=String(dur||1);seek.step='0.05';seek.value='0';
   ui.attr(seek,'aria-label','Audition position');
   seek.oninput=()=>{jump(Number(seek.value));};
   timeEl=ui.el('span','voice-clock','0:00.0 / 0:00.0');
   transport.append(playBtn,seek,timeEl);
   root.append(bar,transport);
   if(places?.length){
    const rowEl=ui.el('div','voice-places');
    places.forEach((p,idx)=>{
     const lbl=(PLACE_LABELS[p.kind]||p.kind)+' · '+clock(p.start)+'–'+clock(p.end);
     const pb=task(ui.btn(lbl,null,()=>{
      selectedPlace=idx;
      placeBtns.forEach((x,i)=>ui.attr(x,'aria-pressed',i===idx));
      if(reasonEl)reasonEl.textContent=p.reason||'';
      jump(p.at||0);
     },lbl,'voice-place-btn'),'place-'+idx);
     ui.attr(pb,'aria-pressed',idx===selectedPlace);
     placeBtns.push(pb);rowEl.append(pb);
    });
    reasonEl=ui.el('p','tool-line small',places[0].reason||'');
    root.append(rowEl,reasonEl);
   }
   // Preload active channel silently so the first click plays immediately.
   void ensure(active);
   return root;
  }
  return {mount,pause:pauseAll,dispose,togglePlay};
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

 function saveBtn(job,index,label,key,cls=''){
  return task(ui.btn(label,'export',async()=>{
   if((await T.ask('save',{id:job.id,index},T.who())).saved)toast('Saved '+label);
  },label,cls),key);
 }

 function cleanupStats(result){
  const items=[],f=result?.found||{},m=result?.measured||{},a=result?.applied||{};
  if(f.voice_to_noise_db!=null)items.push('Voice-to-noise '+f.voice_to_noise_db.toFixed(0)+' dB');
  if(f.hum?.hz!=null)items.push('Hum '+f.hum.hz.toFixed(1)+' Hz');
  if(f.echo_decay_seconds!=null)items.push('Room echo '+f.echo_decay_seconds.toFixed(2)+' s');
  if(m.pause_level_change_db!=null&&a.noise>0)items.push('Pauses '+fmtDb(m.pause_level_change_db));
  if(m.voice_change_db!=null)items.push('Voice change '+fmtDb(m.voice_change_db));
  return items;
 }

 function stageChoice(label,value,onChange,key){
  const choices=[['auto','Auto'],['0','Off'],['0.3','Light (30%)'],['0.6','Medium (60%)'],['1','Strong (100%)']];
  return ui.field(label,task(ui.choice(label,choices,String(value),v=>onChange(v)),key));
 }

 function open(id=null,initialMode='cleanup'){
  if(!ui||!T)return;
  T.keep([],T.who());
  let clipId=id;
  if(clipId){
   const c=ui.clip(clipId);
   if(c?.kind==='video'&&c.detached&&ui.clip(c.detached))clipId=c.detached;
  }
  const c=clipId?ui.clip(clipId):null,a=c&&ui.media(c);
  const mode=initialMode==='mix'?'mix':'cleanup';
  if(mode==='cleanup'&&!isAudioClip(c,a))throw Error('Select a video or audio clip with sound first.');

  const wrap=ui.body();wrap.classList.add('tool-sheet','voice-sheet');
  const s={
   wrap,mode,clipId:c?.id||null,assetId:a?.id||null,movie:ui.movie(),mark:a?T.stamp(a):'',
   fullMode:false,undoAt:null,undoOrigin:null,mixUndoAt:null,drawn:'',
   deck:null,deckJobId:'',deckFull:false,
   mixRows:null,mixRowsRev:'',mixDraft:null,mixBindings:new Map(),
   line:null,meter:null,time:null,goFront:null,
  };
  const stopDeck=()=>{if(s.deck){s.deck.dispose();s.deck=null;s.deckJobId='';}};
  const cleanup=()=>{if(session===s)session=null;stopDeck();};
  session=s;

  function syncMixRows(){
   const rev=ui.movie()+'|'+ui.revision();
   if(s.mixRows&&s.mixRowsRev===rev)return s.mixRows;
   const prevByKey=new Map((s.mixRows||[]).map(r=>[r.key,r]));
   const found=mixCandidates(ui.data(),buildAssetsMap(),ui.fps());
   s.mixRows=found.candidates.map(row=>{
    const prev=prevByKey.get(row.key);
    return prev?{...row,include:prev.include,role:prev.role}:row;
   });
   s.hasTrimOrRetime=found.hasTrimOrRetime;
   s.mixRowsRev=rev;
   return s.mixRows;
  }

  function currentCleanupReq(){
   const clip=s.clipId&&ui.clip(s.clipId),asset=clip&&ui.media(clip);
   if(!isAudioClip(clip,asset))return {error:'Select an audio or video clip with sound on the timeline.'};
   return {req:buildCleanupRequest(clip,asset,savedClean),clip,asset};
  }

  function currentMixReq(){
   const rows=syncMixRows();
   if(!rows.length)return {error:'Add at least one clip with sound to the timeline.'};
   const included=rows.filter(r=>r.include);
   if(!included.length)return {error:'Include at least one track to analyze the mix.'};
   return {req:buildMixRequest(included,buildAssetsMap(),savedMix,ui.data()?.title||'Movie mix'),included};
  }

  function findDoneCleanup(payload){
   if(!payload?.req)return null;
   return T.of(TOOLS.cleanup,payload.asset.id).filter(j=>sameCleanupJob(j,payload.asset,payload.req.settings,T.matches)).findLast(j=>j.status==='done')||null;
  }
  function findLastCleanup(payload){
   if(!payload?.req)return null;
   return T.of(TOOLS.cleanup,payload.asset.id).filter(j=>sameCleanupJob(j,payload.asset,payload.req.settings,T.matches)).at(-1)||null;
  }
  function findDoneMix(){
   return T.byTool(TOOLS.mix).filter(j=>j.status==='done').at(-1)||null;
  }
  function findLastMix(){
   return T.byTool(TOOLS.mix).at(-1)||null;
  }

  const draw=()=>{
   if(!wrap.isConnected){cleanup();return;}
   if(ui.movie()!==s.movie){cleanup();ui.close();return;}

   // Refresh clip context if switching into cleanup without one.
   if(s.mode==='cleanup'&&!s.clipId){
    const pick=[ui.selected(),...ui.under()].filter(Boolean).find(x=>isAudioClip(x,ui.media(x)));
    if(pick){const pa=ui.media(pick);s.clipId=pick.id;s.assetId=pa.id;s.mark=T.stamp(pa);}
   }

   if(s.mode==='cleanup'&&s.undoOrigin&&s.undoAt!==ui.revision()){
    const cur=s.clipId&&ui.clip(s.clipId);
    if(!cur||ui.media(cur)?.id===s.undoOrigin.assetId){
     s.clipId=s.undoOrigin.clipId;s.assetId=s.undoOrigin.assetId;s.mark=s.undoOrigin.mark;
     s.undoOrigin=null;
    }
   }

   const activeTool=s.mode==='cleanup'?TOOLS.cleanup:TOOLS.mix;
   const working=s.mode==='cleanup'
    ?(s.assetId?T.busy(TOOLS.cleanup,s.assetId):false)
    :T.byTool(TOOLS.mix).some(openJob);
   const activeJob=s.mode==='cleanup'
    ?(s.assetId?T.latest(TOOLS.cleanup,s.assetId):null)
    :T.byTool(TOOLS.mix).find(openJob)||null;
   const away=!!(activeJob&&activeJob.elsewhere&&openJob(activeJob));
   const startErr=s.mode==='cleanup'&&s.assetId?T.problem(TOOLS.cleanup,s.assetId):'';

   let cleanPayload=null,cleanDone=null,cleanLast=null;
   let mixPayload=null,mixDone=null,mixLast=null;
   if(s.mode==='cleanup'){
    try{cleanPayload=currentCleanupReq();}catch(e){cleanPayload={error:String(e.message||e)};}
    cleanDone=findDoneCleanup(cleanPayload);
    cleanLast=findLastCleanup(cleanPayload);
   }else{
    try{mixPayload=currentMixReq();}catch(e){mixPayload={error:String(e.message||e)};}
    mixDone=findDoneMix();
    mixLast=findLastMix();
    if(mixDone&&(!s.mixDraft||s.mixDraftJob!==mixDone.id)){
     s.mixDraft=structuredClone(mixDone.result.settings);
     s.mixDraftJob=mixDone.id;
     s.mixEdited=false;
    }
   }

   const shownJob=s.mode==='cleanup'?cleanDone:mixDone;
   const sig=[
    s.mode,s.clipId||'',s.assetId||'',s.fullMode,s.undoAt===ui.revision(),s.mixUndoAt===ui.revision(),
    working,away,startErr,shownJob?.id||'',cleanLast?.id||'',cleanLast?.status||'',mixLast?.id||'',mixLast?.status||'',
    s.mode==='cleanup'?JSON.stringify(cleanPayload?.req?.settings||{}):JSON.stringify([savedMix,s.mixEdited,(s.mixRows||[]).map(r=>[r.key,r.include,r.role]),s.mixDraft?.master?.target_lufs]),
    cleanPayload?.error||'',mixPayload?.error||'',
   ].join('|');

   if(s.drawn!==sig){
    const held=wrap.contains(document.activeElement)?document.activeElement:null;
    const key=held?.dataset.task,first=!s.drawn;
    s.drawn=sig;s.line=null;s.meter=null;s.time=null;s.goFront=null;
    stopDeck();
    wrap.replaceChildren();

    const titleEl=document.querySelector('#utility[data-panel=movie-voice-assist] #panelHeader h2');
    if(titleEl)titleEl.textContent=s.mode==='mix'?'Mix assistant':'Voice cleanup';
    // 2-mode switcher
    const modes=ui.el('div','movie-segments voice-modes');
    for(const [m,lbl] of [['cleanup','Clean voice'],['mix','Mix assistant']]){
     const b=task(ui.btn(lbl,null,()=>{
      if(s.mode===m)return;
      stopDeck();s.mode=m;s.fullMode=false;draw();
     },lbl),'mode-'+m);
     ui.attr(b,'aria-pressed',s.mode===m);
     modes.append(b);
    }
    wrap.append(modes);

    if(s.mode==='cleanup'){
     drawCleanup(cleanPayload,cleanDone,cleanLast,working,away,startErr);
    }else{
     drawMix(mixPayload,mixDone,mixLast,working,away);
    }

    if(held)((key&&wrap.querySelector('[data-task="'+key+'"]'))||wrap.querySelector('button:not([hidden]):not(:disabled)'))?.focus({preventScroll:true});
    else if(first)wrap.parentElement.scrollTop=0;
   }

   if(s.line){
    const subj=s.mode==='cleanup'?s.assetId:activeJob?.subject||'';
    const p=away?{line:'Another Studio window is working on this.',time:'',value:null,front:null}:T.progress(activeTool,subj);
    if(s.line.textContent!==p.line)s.line.textContent=p.line;
    s.time.textContent=p.time;s.time.hidden=!p.time;
    s.goFront.hidden=!p.front;
    s.meter.hidden=p.value==null;if(p.value!=null)s.meter.value=p.value;
   }
  };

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

  function drawCleanup(payload,done,last,working,away,startErr){
   const form=ui.el('div','voice-form');
   if(payload.error){
    form.append(ui.el('p','tool-line',payload.error));
   }else{
    const rangeRow=ui.el('label','movie-slider'),range=task(ui.el('input'),'strength'),out=ui.el('output');
    range.type='range';range.min='0';range.max='100';range.step='5';range.value=String(Math.round(savedClean.amount*100));
    ui.attr(range,'aria-label','Strength');
    const showAmt=()=>{out.textContent=range.value+'%';ui.attr(range,'aria-valuetext',out.textContent);};
    range.oninput=()=>{showAmt();savedClean.amount=Number(range.value)/100;};
    range.onchange=()=>draw();
    showAmt();rangeRow.append(ui.el('span','','Strength'),range,out);
    form.append(rangeRow);

    const more=ui.el('details','tool-more');more.append(ui.el('summary','','Options'));
    more.append(
     stageChoice('Noise',savedClean.noise,v=>{savedClean.noise=v;draw();},'noise'),
     stageChoice('Hum',savedClean.hum,v=>{savedClean.hum=v;draw();},'hum'),
     stageChoice('Echo',savedClean.echo,v=>{savedClean.echo=v;draw();},'echo'),
    );
    const decayInput=ui.el('input');decayInput.type='number';decayInput.min='0.1';decayInput.max='5';decayInput.step='0.1';decayInput.placeholder='Auto';
    decayInput.value=savedClean.echo_decay;
    ui.attr(decayInput,'aria-label','Echo decay seconds');
    decayInput.onchange=()=>{savedClean.echo_decay=decayInput.value;draw();};
    more.append(ui.field('Echo decay (s)',decayInput));

    const rtWrap=ui.el('div','voice-roomtone');
    rtWrap.append(ui.el('span','tool-line small','Room tone sample (optional)'));
    const rtGrid=ui.el('div','voice-rt-grid');
    const startIn=ui.el('input');startIn.type='number';startIn.min='0';startIn.step='0.1';startIn.placeholder='Start s';
    const endIn=ui.el('input');endIn.type='number';endIn.min='0.2';endIn.step='0.1';endIn.placeholder='End s';
    ui.attr(startIn,'aria-label','Room tone start seconds');
    ui.attr(endIn,'aria-label','Room tone end seconds');
    if(savedClean.room_tone){startIn.value=String(savedClean.room_tone.start);endIn.value=String(savedClean.room_tone.end);}
    const commitRt=()=>{
     const a=startIn.value,b=endIn.value;
     if(a===''&&b===''){savedClean.room_tone=null;}
     else if(Number.isFinite(Number(a))&&Number.isFinite(Number(b))&&Number(b)-Number(a)>=0.2){
      savedClean.room_tone={start:round2(Math.max(0,Number(a))),end:round2(Number(b))};
     }
     draw();
    };
    startIn.onchange=endIn.onchange=commitRt;
    rtGrid.append(startIn,endIn);
    const rtBtns=ui.row(
     task(ui.btn('Use In / Out','in',()=>{
      const rt=roomToneFromRange(payload.clip,payload.asset,ui.range?.(),ui.fps());
      if(!rt)throw Error('Mark at least 0.2 seconds inside this clip first.');
      savedClean.room_tone=rt;if(savedClean.noise==='auto')savedClean.noise='0.6';draw();
     },'Use In / Out'),'rt-range'),
     task(ui.btn('Around playhead','mark',()=>{
      const rt=roomToneAroundPlayhead(payload.clip,payload.asset,ui.now?.(),ui.fps(),0.6);
      if(!rt)throw Error('Move the playhead onto this clip first.');
      savedClean.room_tone=rt;if(savedClean.noise==='auto')savedClean.noise='0.6';draw();
     },'Around playhead'),'rt-playhead'),
    );
    if(savedClean.room_tone){
     rtBtns.append(task(ui.btn('Clear','close',()=>{savedClean.room_tone=null;draw();},'Clear'),'rt-clear'));
    }
    rtWrap.append(rtGrid,rtBtns);
    more.append(rtWrap);

    const remLbl=ui.el('label','tool-place'),remCb=task(ui.el('input'),'keep-removed');
    remCb.type='checkbox';remCb.checked=savedClean.removed;
    remCb.onchange=()=>{savedClean.removed=remCb.checked;draw();};
    remLbl.append(remCb,ui.el('span','','Keep full removed sound file'));
    more.append(remLbl);
    if(savedClean.room_tone||s.openOptions)more.open=true;
    form.append(more);
   }
   wrap.append(form);

   const runClean=()=>{
    s.openOptions=false;s.fullMode=false;
    const p=currentCleanupReq();
    if(p.error)throw Error(p.error);
    return T.start(TOOLS.cleanup,p.asset.id,p.req);
   };
   if(working){
    drawBusy(TOOLS.cleanup,s.assetId,'Clean voice',away);
   }else{
    const goLabel=done?'Clean again':'Clean voice';
    const goBtn=task(ui.btn(goLabel,'audio',runClean,goLabel,done?'':'commit'),'analyze');
    goBtn.disabled=!!payload.error;
    const row=ui.row(goBtn);
    if(s.undoAt===ui.revision())row.append(task(ui.btn('Undo','back',()=>{ui.undo();draw();},'Undo'),'undo'));
    wrap.append(row);
   }

   if(!working&&(startErr||last&&last!==done&&last.status!=='done')){
    const text=startErr||(last.status==='cancelled'?'Cancelled. Nothing was changed.':last.error||'This did not finish.');
    const p=ui.el('p','tool-line strong',text);ui.attr(p,'role','status');wrap.append(p);
    if(last?.detail&&!startErr){
     const d=ui.el('details','tool-more');d.append(ui.el('summary','','Details'),ui.el('p','muted',last.detail));wrap.append(d);
    }
   }

   if(done&&!working){
    const r=done.result,card=ui.el('div','voice-card');
    const isWarn=r.verdict==='possible loss';
    const badge=ui.el('span','voice-verdict'+(isWarn?' warn':''),VERDICT_LABELS[r.verdict]||r.verdict);
    const head=ui.el('div','voice-card-head');head.append(badge);
    if(r.sample_rate)head.append(ui.el('span','voice-meta',(r.sample_rate/1000).toFixed(r.sample_rate%1000?1:0)+' kHz · '+r.channels+' ch'));
    card.append(head,ui.el('p','tool-line strong',r.message));

    const stats=cleanupStats(r);
    if(stats.length){
     const line=ui.el('p','color-stats');
     for(const st of stats)line.append(ui.el('span','',st));
     card.append(line);
    }

    const origIdx=fileIndexByRole(done,'original'),prevIdx=fileIndexByRole(done,'preview'),takenIdx=fileIndexByRole(done,'taken_out');
    const cleanedIdx=fileIndexByRole(done,'cleaned'),removedIdx=fileIndexByRole(done,'removed');
    const hasComp=origIdx>=0&&prevIdx>=0&&takenIdx>=0;
    if(hasComp||cleanedIdx>=0){
     const useFull=s.fullMode||!hasComp;
     const channels=useFull
      ?[{role:'cleaned',label:'Full cleaned',index:cleanedIdx},...(removedIdx>=0?[{role:'removed',label:'Full removed',index:removedIdx}]:[])]
      :[{role:'original',label:'Original',index:origIdx},{role:'preview',label:'Cleaned',index:prevIdx},{role:'taken_out',label:'Taken out',index:takenIdx}];
     s.deck=makeDeck(done.id,channels,useFull?null:r.comparison?.places,()=>ui.pause?.());
     s.deckJobId=done.id;
     card.append(s.deck.mount());
     if(hasComp&&cleanedIdx>=0){
      const swap=task(ui.btn(useFull?'Back to comparison clips':'Play full cleaned file','audio',()=>{
       s.fullMode=!s.fullMode;draw();
      },useFull?'Back to comparison clips':'Play full cleaned file'),'toggle-full');
      card.append(swap);
     }
    }

    if(r.next_step?.message){
     const ns=ui.el('div','voice-next');
     ns.append(ui.el('p','tool-line small',r.next_step.message));
     ns.append(task(ui.btn('Mark room tone around playhead','mark',()=>{
      const rt=roomToneAroundPlayhead(payload.clip,payload.asset,ui.now?.(),ui.fps(),0.6);
      if(!rt)throw Error('Move the playhead onto this clip first.');
      savedClean.room_tone=rt;savedClean.noise='0.6';s.openOptions=true;draw();
     },'Mark room tone around playhead'),'next-step'));
     card.append(ns);
    }

    if(r.warnings?.length){
     const ul=ui.el('ul','tool-list found');
     for(const w of r.warnings)ul.append(ui.el('li','',w));
     card.append(ul);
    }

    const actions=ui.el('div','color-actions');
    const applyCls=r.recommend==='listen'?'commit':'';
    const applyBtn=task(ui.btn('Apply to clip','check',async()=>{
     if(ui.movie()!==s.movie)throw Error('This movie changed. Open Voice cleanup again.');
     const cur=ui.clip(s.clipId),curAsset=cur&&ui.media(cur);
     if(!cur||!curAsset||T.stamp(curAsset)!==s.mark)throw Error('This clip changed. Clean it again.');
     if(cleanedIdx<0)throw Error('The cleaned sound file is missing.');
     const res=await T.ask('look',{id:done.id,index:cleanedIdx},T.who());
     const cleanedAsset=await ui.importFile(res.path);
     stopDeck();
     s.undoOrigin={clipId:s.clipId,assetId:s.assetId,mark:s.mark};
     let nextId=s.clipId;
     ui.edit('Apply voice cleanup',d=>{
      nextId=applyCleanupToMovie(d,s.clipId,cleanedAsset,cur.name||curAsset.name||'Voice');
     });
     s.undoAt=ui.revision();s.clipId=nextId;
     const nc=ui.clip(nextId),na=nc&&ui.media(nc);
     if(na){s.assetId=na.id;s.mark=T.stamp(na);}
     toast('Applied cleaned audio · Ctrl+Z to undo');
     draw();
    },'Apply to clip',applyCls),'apply');
    const saveRow=ui.row(applyBtn);
    if(cleanedIdx>=0)saveRow.append(saveBtn(done,cleanedIdx,'Save cleaned WAV','save-cleaned'));
    actions.append(saveRow);
    if(removedIdx>=0)actions.append(ui.row(saveBtn(done,removedIdx,'Save removed WAV','save-removed')));
    actions.append(twoStepRemove('remove-clean',done,()=>draw()));
    card.append(actions);
    wrap.append(card);
   }
  }

  function drawMix(payload,done,last,working){
   const form=ui.el('div','voice-form');
   if(payload.error&&!done){
    form.append(ui.el('p','tool-line',payload.error));
   }else{
    const rows=syncMixRows();
    if(rows.length){
     const list=ui.el('div','voice-tracks');
     for(const r of rows){
      const rowEl=ui.el('div','voice-track-row');
      const cb=task(ui.el('input'),'mix-inc-'+r.key);cb.type='checkbox';cb.checked=r.include;
      cb.onchange=()=>{r.include=cb.checked;draw();};
      const meta=ui.el('span','voice-track-meta');
      meta.append(ui.el('strong','',r.name),ui.el('small','muted',clock(r.start)));
      const sel=task(ui.choice('Role for '+r.name,[['voice','Voice'],['music','Music'],['effects','Effects']],r.role,v=>{r.role=v;draw();}),'mix-role-'+r.key);
      rowEl.append(cb,meta,sel);list.append(rowEl);
     }
     form.append(list);
     if(s.hasTrimOrRetime){
      form.append(ui.el('p','tool-line small','Some clips are trimmed or retimed. The mix assistant reads each source file from its start time.'));
     }
    }
    const targetChoices=TARGET_PRESETS.map(([v,l])=>[String(v),l]);
    form.append(ui.field('Loudness target',task(ui.choice('Loudness target',targetChoices,String(savedMix.target_lufs),v=>{
     savedMix.target_lufs=Number(v);
     if(s.mixDraft?.master){s.mixDraft.master.target_lufs=savedMix.target_lufs;s.mixEdited=true;}
     draw();
    }),'target-lufs')));

    const more=ui.el('details','tool-more');more.append(ui.el('summary','','Options'));
    const leadIn=ui.el('input');leadIn.type='number';leadIn.min='3';leadIn.max='30';leadIn.step='1';leadIn.value=String(savedMix.voice_lead_db);
    leadIn.onchange=()=>{savedMix.voice_lead_db=clamp(Number(leadIn.value)||15,3,30);draw();};
    const restIn=ui.el('input');restIn.type='number';restIn.min='0';restIn.max='30';restIn.step='1';restIn.value=String(savedMix.music_rest_db);
    restIn.onchange=()=>{savedMix.music_rest_db=clamp(Number(restIn.value)||8,0,30);draw();};
    const peakIn=ui.el('input');peakIn.type='number';peakIn.min='-9';peakIn.max='-0.5';peakIn.step='0.5';peakIn.value=String(savedMix.true_peak);
    peakIn.onchange=()=>{savedMix.true_peak=clamp(Number(peakIn.value)||-1.5,-9,-0.5);draw();};
    const duckLbl=ui.el('label','tool-place'),duckCb=task(ui.el('input'),'mix-ducking');duckCb.type='checkbox';duckCb.checked=savedMix.ducking;
    duckCb.onchange=()=>{savedMix.ducking=duckCb.checked;draw();};duckLbl.append(duckCb,ui.el('span','','Duck music under voice'));
    const eqLbl=ui.el('label','tool-place'),eqCb=task(ui.el('input'),'mix-eq');eqCb.type='checkbox';eqCb.checked=savedMix.eq;
    eqCb.onchange=()=>{savedMix.eq=eqCb.checked;draw();};eqLbl.append(eqCb,ui.el('span','','Gentle speech EQ'));
    const stemsLbl=ui.el('label','tool-place'),stemsCb=task(ui.el('input'),'mix-stems');stemsCb.type='checkbox';stemsCb.checked=savedMix.stems;
    stemsCb.onchange=()=>{savedMix.stems=stemsCb.checked;draw();};stemsLbl.append(stemsCb,ui.el('span','','Also export role stems'));
    more.append(ui.field('Voice lead (dB)',leadIn),ui.field('Music between speech (dB)',restIn),ui.field('True peak limit (dB)',peakIn),duckLbl,eqLbl,stemsLbl);
    form.append(more);
   }
   wrap.append(form);

   const runMix=()=>{
    const p=currentMixReq();
    if(p.error)throw Error(p.error);
    s.mixBindings.set('pending',p.included.map(r=>({clipId:r.clipId,assetId:r.assetId,name:r.name})));
    s.mixEdited=false;
    return T.start(TOOLS.mix,p.req.media.id,p.req);
   };
   if(working){
    const running=T.byTool(TOOLS.mix).find(openJob);
    drawBusy(TOOLS.mix,running?.subject||'','Mix assistant',!!running?.elsewhere);
   }else{
    const goLabel=done?'Analyze again':'Analyze mix';
    const goBtn=task(ui.btn(goLabel,'music',runMix,goLabel,done?'':'commit'),'analyze-mix');
    goBtn.disabled=!!payload.error;
    const row=ui.row(goBtn);
    if(s.mixUndoAt===ui.revision())row.append(task(ui.btn('Undo','back',()=>{ui.undo();draw();},'Undo'),'undo-mix'));
    wrap.append(row);
   }

   if(!working&&last&&last!==done&&last.status!=='done'){
    const text=last.status==='cancelled'?'Cancelled. Nothing was changed.':last.error||'This did not finish.';
    const p=ui.el('p','tool-line strong',text);ui.attr(p,'role','status');wrap.append(p);
   }

   if(done&&!working){
    const r=done.result,card=ui.el('div','voice-card');
    // Reconstruct bindings from current mix tracks if opened after restart.
    const bindings=s.mixBindings.get(done.id)||s.mixBindings.get('pending')||(()=>{
     const rows=syncMixRows();
     return (r.settings?.tracks||[]).map((t,i)=>{
      const src=done.sources?.[i];
      const match=rows.find(x=>x.assetId===src?.id&&Math.abs(x.start-(t.start||0))<0.1)||rows.find(x=>x.assetId===src?.id)||rows[i];
      return {clipId:match?.clipId||null,assetId:src?.id||match?.assetId||'',name:t.name};
     });
    })();
    s.mixBindings.set(done.id,bindings);

    const b=r.before||{},a=r.after||{};
    const metric=(lbl,val)=>{const cell=ui.el('div','voice-metric');cell.append(ui.el('small','',lbl),ui.el('strong','',val));return cell;};
    const pair=(x,y,unit)=>(x==null?'—':Number(x).toFixed(1))+' → '+(y==null?'—':Number(y).toFixed(1))+' '+unit;
    const pairSigned=(x,y,unit)=>{const f=v=>v==null?'—':(v>0?'+':'')+Number(v).toFixed(1);return f(x)+' → '+f(y)+' '+unit;};
    const metrics=ui.el('div','voice-metrics');
    metrics.append(
     metric('Loudness',pair(b.lufs,a.lufs,'LUFS')),
     metric('True peak',pair(b.true_peak,a.true_peak,'dB')),
     metric('Voice lead',pairSigned(b.voice_over_rest_db,a.voice_over_rest_db,'dB')),
    );
    card.append(metrics);

    const beforeIdx=fileIndexByRole(done,'before'),mixIdx=fileIndexByRole(done,'mix');
    if(beforeIdx>=0&&mixIdx>=0){
     s.deck=makeDeck(done.id,[{role:'before',label:'Original',index:beforeIdx},{role:'mix',label:'Proposed mix',index:mixIdx}],null,()=>ui.pause?.());
     s.deckJobId=done.id;
     card.append(s.deck.mount());
    }

    // Editable proposed track adjustments
    const draftTracks=s.mixDraft?.tracks||r.settings?.tracks||[];
    const list=ui.el('div','voice-tracks');
    draftTracks.forEach((t,i)=>{
     const rowEl=ui.el('div','voice-track-edit');
     const top=ui.el('div','voice-track-edit-top');
     const mute=task(ui.el('input'),'edit-mute-'+i);mute.type='checkbox';mute.checked=!t.mute;
     ui.attr(mute,'aria-label','Enable '+t.name);
     mute.onchange=()=>{t.mute=!mute.checked;s.mixEdited=true;draw();};
     top.append(mute,ui.el('strong','',t.name),ui.el('span','voice-meta',ROLE_LABELS[t.role]||t.role));
     const gain=ui.el('input');gain.type='number';gain.min='-60';gain.max='30';gain.step='0.5';gain.value=String(t.gain_db??0);
     ui.attr(gain,'aria-label','Gain dB for '+t.name);
     gain.onchange=()=>{t.gain_db=round2(clamp(Number(gain.value)||0,-60,30));s.mixEdited=true;draw();};
     const gainWrap=ui.el('label','voice-gain-wrap');gainWrap.append(gain,ui.el('span','','dB'));
     const bottom=ui.el('div','voice-track-edit-bottom');
     const tags=[];
     if(t.duck?.depth_db>=1)tags.push('Duck −'+Number(t.duck.depth_db).toFixed(1)+' dB');
     if(t.eq?.length)tags.push(t.eq.length+' EQ');
     if(t.channels&&t.channels!=='both')tags.push(CHANNEL_LABELS[t.channels]||t.channels);
     if(Math.abs(t.balance_db||0)>=0.5)tags.push('Balance '+fmtDb(t.balance_db));
     const tagRow=ui.el('div','voice-tags');
     for(const tag of tags)tagRow.append(ui.el('span','',tag));
     bottom.append(tagRow,gainWrap);
     rowEl.append(top,bottom);
     list.append(rowEl);
    });
    card.append(list);

    if(s.mixEdited){
     card.append(ui.row(task(ui.btn('Re-render preview','redo',()=>{
      const req=buildEditedMixRequest(s.mixDraft,bindings,buildAssetsMap(),{stems:savedMix.stems},ui.data()?.title||'Movie mix');
      s.mixBindings.set('pending',bindings);s.mixEdited=false;
      return T.start(TOOLS.mix,req.media.id,req);
     },'Re-render preview','commit'),'rerender-mix')));
    }

    if(r.notes?.length||r.warnings?.length){
     const d=ui.el('details','tool-more');d.append(ui.el('summary','','Notes & warnings'));
     const ul=ui.el('ul','tool-list');
     for(const n of r.notes||[])ul.append(ui.el('li','',n));
     for(const w of r.warnings||[])ul.append(ui.el('li','',w));
     d.append(ul);card.append(d);
    }

    const actions=ui.el('div','color-actions');
    const applyBtn=task(ui.btn('Apply mix to timeline','check',()=>{
     if(ui.movie()!==s.movie)throw Error('This movie changed. Open Mix assistant again.');
     let outcome=null;
     ui.edit('Apply mix assistant',d=>{outcome=applyMixToMovie(d,bindings,r);});
     s.mixUndoAt=ui.revision();
     const parts=['Applied mix to '+outcome.appliedCount+(outcome.appliedCount===1?' clip':' clips')];
     if(outcome.skippedLocked)parts.push(outcome.skippedLocked+' locked skipped');
     if(outcome.hasEqOrCentering)parts.push('use rendered mix WAV for EQ & centering');
     toast(parts.join(' · '));
     draw();
    },'Apply mix to timeline','commit'),'apply-mix');
    const primaryRow=ui.row(applyBtn);
    if(mixIdx>=0){
     primaryRow.append(task(ui.btn('Add mix WAV to Media','new',async()=>{
      const res=await T.ask('look',{id:done.id,index:mixIdx},T.who());
      const mixAsset=await ui.importFile(res.path);
      ui.edit('Add mix WAV to Media',d=>{
       if(!d.assets.some(x=>x.path===mixAsset.path&&x.size===mixAsset.size&&String(x.modified)===String(mixAsset.modified))){
        d.assets.push({...mixAsset,name:(ui.data()?.title||'Movie')+' · Mix'});
       }
      });
      toast('Added rendered mix WAV to Media');
     },'Add mix WAV to Media'),'add-mix-media'));
    }
    actions.append(primaryRow);
    const saveRow=ui.row();
    if(mixIdx>=0)saveRow.append(saveBtn(done,mixIdx,'Save mix WAV','save-mix'));
    for(const [role,lbl] of [['stem_voice','Voice stem'],['stem_music','Music stem'],['stem_effects','Effects stem']]){
     const idx=fileIndexByRole(done,role);
     if(idx>=0)saveRow.append(saveBtn(done,idx,lbl,'save-'+role));
    }
    if(saveRow.childElementCount)actions.append(saveRow);
    actions.append(twoStepRemove('remove-mix',done,()=>draw()));
    card.append(actions);
    wrap.append(card);
   }
  }

  s.draw=draw;
  ui.panel('voice-assist',mode==='mix'?'Mix assistant':'Voice cleanup',wrap,cleanup);
  draw();
  T.look().then(()=>{if(session===s)draw();}).catch(()=>{});
 }

 function openHere(mode='cleanup'){
  if(mode==='mix')return open(null,'mix');
  const list=[ui.selected(),...ui.under()].filter(Boolean);
  const c=list.find(x=>{
   if(x.kind==='video'&&x.detached)return isAudioClip(ui.clip(x.detached),ui.media(ui.clip(x.detached)));
   return isAudioClip(x,ui.media(x));
  });
  if(!c)throw Error('Select a video or audio clip with sound on the timeline first.');
  ui.select(c.id);
  return open(c.id,'cleanup');
 }

 const shows=(subject,tool)=>!!(session?.wrap.isConnected&&(tool===TOOLS.mix?session.mode==='mix':session.mode==='cleanup'&&session.assetId===subject));
 const draw=()=>{session?.draw?.();};
 const edited=()=>{session?.draw?.();};
 const reset=()=>{if(session){session.deck?.dispose();session=null;}};
 const keys=e=>{
  if(session?.deck&&e.code==='Space'&&!e.target.closest('input,select,textarea,button')){
   session.deck.togglePlay();return true;
  }
  return false;
 };

 return {install,open,openHere,openMix:()=>open(null,'mix'),shows,draw,edited,reset,keys,model};
})();
if(typeof module!=='undefined'&&module.exports)module.exports=voiceAssist;
