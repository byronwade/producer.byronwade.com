'use strict';
// Seamless music retiming & dialogue-safe beat-aligned cuts via media-music.
// Zero innerHTML. Reuses verified beat-detect results and protects dialogue tracks.
const musicAssist=(()=>{
 const RETIME_TOOL='retime-music';
 const BEATS_TOOL='beat-detect';
 const SNAP_MODES=[
  ['beats','Every beat'],
  ['downbeats','Bar starts (downbeats)'],
  ['half-beats','Half-beats'],
 ];

 const isAudioClip=(c,a)=>!!c&&!!a&&!a.offline&&(c.kind==='audio'||!!a.audio?.length)&&c.speed!==0&&!c.reverse;
 const round2=n=>Math.round((Number(n)||0)*100)/100;
 const clock=s=>{const n=Math.max(0,Number(s)||0),m=Math.floor(n/60);return m+':'+(n%60).toFixed(1).padStart(4,'0');};

 function extractPictureCuts(data,trackId,fps){
  if(!data||!Array.isArray(data.clips)||!trackId)return [];
  const rate=Math.max(1,Number(fps)||30);
  const list=data.clips
   .filter(c=>c.track===trackId&&['video','image'].includes(c.kind))
   .slice()
   .sort((a,b)=>a.at-b.at||a.n-b.n);
  const cuts=[];
  for(let i=0;i+1<list.length;i++){
   const left=list[i],right=list[i+1];
   const leftEnd=left.at+left.n;
   if(Math.abs(right.at-leftEnd)<=1){
    const frame=right.at;
    cuts.push({
     id:'cut-'+left.id+'-'+right.id,
     time:Math.round((frame/rate)*1e6)/1e6,
     frame,
     leftId:left.id,
     rightId:right.id,
     leftName:left.name||'Clip '+(i+1),
     rightName:right.name||'Clip '+(i+2),
    });
   }
  }
  return cuts;
 }

 function extractDialogueRanges(data,fps){
  if(!data||!Array.isArray(data.tracks)||!Array.isArray(data.clips))return [];
  const rate=Math.max(1,Number(fps)||30);
  const dialogueTracks=new Set(data.tracks.filter(t=>t.role==='dialogue'&&!t.mute).map(t=>t.id));
  if(!dialogueTracks.size)return [];
  const raw=data.clips
   .filter(c=>dialogueTracks.has(c.track)&&!c.mute&&c.n>0)
   .map(c=>({start:Math.round((c.at/rate)*1e6)/1e6,end:Math.round(((c.at+c.n)/rate)*1e6)/1e6}))
   .sort((a,b)=>a.start-b.start||a.end-b.end);
  const merged=[];
  for(const r of raw){
   const last=merged.at(-1);
   if(last&&r.start<=last.end)last.end=Math.max(last.end,r.end);
   else merged.push({...r});
  }
  return merged;
 }

 function buildRetimeRequest(clip,asset,opts={}){
  if(!isAudioClip(clip,asset))throw Error('Select a clip with sound first.');
  const seconds=Number(opts.seconds);
  if(!Number.isFinite(seconds)||seconds<5||seconds>7200)throw Error('Enter a target length between 5 and 7200 seconds.');
  const settings={seconds:round2(seconds)};
  if(opts.beatsJobId)settings.beats_job_id=String(opts.beatsJobId);
  if(typeof opts.wholePhrasesOnly==='boolean')settings.whole_phrases_only=opts.wholePhrasesOnly;
  if(opts.maxSpeedPercent!=null&&Number.isFinite(Number(opts.maxSpeedPercent))){
   const sp=Number(opts.maxSpeedPercent);
   if(sp<0||sp>3)throw Error('Speed adjustment must be between 0% and 3%.');
   settings.max_speed_change_percent=round2(sp);
  }
  if(opts.toleranceSeconds!=null&&Number.isFinite(Number(opts.toleranceSeconds))){
   const tol=Number(opts.toleranceSeconds);
   if(tol<0.01||tol>30)throw Error('Tolerance must be between 0.01 and 30 seconds.');
   settings.tolerance_seconds=round2(tol);
  }
  if(opts.crossfadeMs!=null&&Number.isFinite(Number(opts.crossfadeMs))){
   const cf=Number(opts.crossfadeMs);
   if(cf<5||cf>400)throw Error('Crossfade must be between 5 and 400 ms.');
   settings.crossfade_ms=Math.round(cf);
  }
  if(Array.isArray(opts.avoid)&&opts.avoid.length)settings.avoid=opts.avoid;
  return {
   tool:RETIME_TOOL,
   media:{id:asset.id,grant:asset.grant||'',size:asset.size??null,modified:asset.modified||null},
   settings,
  };
 }

 function buildLengthsRequest(clip,asset,opts={}){
  if(!isAudioClip(clip,asset))throw Error('Select a clip with sound first.');
  const req={
   media:{id:asset.id,grant:asset.grant||'',size:asset.size??null,modified:asset.modified||null},
  };
  if(opts.beatsJobId)req.beats_job_id=String(opts.beatsJobId);
  if(typeof opts.wholePhrasesOnly==='boolean')req.whole_phrases_only=opts.wholePhrasesOnly;
  if(opts.toSeconds!=null&&Number.isFinite(Number(opts.toSeconds))&&Number(opts.toSeconds)>=5){
   req.to_seconds=round2(Number(opts.toSeconds));
  }
  return req;
 }

 function buildAlignRequest(cuts,musicClip,musicAsset,opts={}){
  const list=Array.isArray(cuts)?cuts:[];
  if(!list.length)throw Error('No cuts found on the selected picture track.');
  const req={
   cuts:list.map(c=>({id:String(c.id),time:Number(c.time),locked:!!(opts.lockedIds?.has?.(c.id)||c.locked)})),
   snap_to:['beats','downbeats','half-beats'].includes(opts.snapTo)?opts.snapTo:'beats',
   prefer_downbeats:opts.preferDownbeats!==false,
   limit_ms:Math.max(0,Math.min(5000,Number(opts.limitMs??200))),
   dialogue_margin_ms:Math.max(0,Math.min(2000,Number(opts.dialogueMarginMs??50))),
   shortest_shot:Math.max(0,Math.min(60,Number(opts.shortestShot??0.3))),
  };
  if(opts.fps)req.fps=String(opts.fps);
  if(opts.beatsJobId){
   req.beats_job_id=String(opts.beatsJobId);
  }else if(isAudioClip(musicClip,musicAsset)){
   req.media={id:musicAsset.id,grant:musicAsset.grant||'',size:musicAsset.size??null,modified:musicAsset.modified||null};
  }else{
   throw Error('Find beats on the music clip first.');
  }
  if(musicClip&&opts.fpsNum>0){
   req.music_start=round2((musicClip.at||0)/opts.fpsNum);
   req.music_from=round2(musicClip.src||0);
  }
  if(opts.protectDialogue!==false&&Array.isArray(opts.protectedRanges)&&opts.protectedRanges.length){
   req.protected=opts.protectedRanges;
  }
  return req;
 }

 function applyAlignedCuts(data,changes,trackId,M){
  if(!data||!Array.isArray(changes)||!M)return {applied:0,skipped:0};
  const fps=M.rate(data.rate);
  const assets=new Map((data.assets||[]).map(a=>[a.id,a]));
  const cuts=extractPictureCuts(data,trackId,fps);
  const byId=new Map(cuts.map(c=>[c.id,c]));
  let applied=0,skipped=0;
  for(const ch of changes){
   if(!ch?.moved)continue;
   const meta=byId.get(ch.id);
   if(!meta){skipped++;continue;}
   const leftIdx=data.clips.findIndex(c=>c.id===meta.leftId);
   const rightIdx=data.clips.findIndex(c=>c.id===meta.rightId);
   if(leftIdx<0||rightIdx<0){skipped++;continue;}
   const left=data.clips[leftIdx],right=data.clips[rightIdx];
   const targetFrame=Math.round(Number(ch.after)*fps);
   const delta=targetFrame-right.at;
   if(delta===0)continue;
   const nextLeftN=left.n+delta;
   const nextRightAt=right.at+delta;
   const nextRightN=right.n-delta;
   const rightSpeed=right.speed??1;
   const nextRightSrc=Math.max(0,(right.src||0)+(delta*rightSpeed)/fps);
   if(nextLeftN<1||nextRightN<1||nextRightAt<0||(right.src||0)+(delta*rightSpeed)/fps<-1e-4){
    skipped++;continue;
   }
   const leftA=assets.get(left.asset),rightA=assets.get(right.asset);
   const nextLeft={...left,n:nextLeftN};
   const nextRight={...right,at:nextRightAt,n:nextRightN,src:nextRightSrc};
   const leftOk=!leftA||leftA.offline||left.kind==='image'||M.fitsMedia(nextLeft,leftA,fps);
   const rightOk=!rightA||rightA.offline||right.kind==='image'||M.fitsMedia(nextRight,rightA,fps);
   if(!leftOk||!rightOk){skipped++;continue;}
   data.clips[leftIdx]=nextLeft;
   data.clips[rightIdx]=nextRight;
   applied++;
  }
  return {applied,skipped};
 }

 function applyRetimedMusic(data,clipId,newAsset,addMarkers,beats,M){
  if(!data||!clipId||!newAsset||!M)throw Error('Could not replace the music clip.');
  const clipIdx=data.clips.findIndex(c=>c.id===clipId);
  if(clipIdx<0)throw Error('Select the music clip again.');
  const clip=data.clips[clipIdx];
  if(!Array.isArray(data.assets))data.assets=[];
  const same=data.assets.find(x=>x.id===newAsset.id||(x.path&&x.path===newAsset.path&&x.size===newAsset.size&&String(x.modified)===String(newAsset.modified)));
  const use=same||newAsset;
  if(!same)data.assets.push(newAsset);
  const fps=M.rate(data.rate);
  data.clips[clipIdx]={...clip,asset:use.id,src:0,n:Math.max(1,Math.round(Number(use.duration||newAsset.duration||1)*fps))};
  if(addMarkers&&Array.isArray(beats)&&beats.length){
   if(!Array.isArray(data.markers))data.markers=[];
   for(const t of beats){
    const at=clip.at+Math.round(Number(t)*fps);
    if(at>=0&&!data.markers.some(m=>Math.abs(m.at-at)<=1)){
     data.markers.push({id:M.uid(),name:'Beat',at});
    }
   }
  }
  return clip.id;
 }

 const model={
  SNAP_MODES,
  isAudioClip,
  extractPictureCuts,
  extractDialogueRanges,
  buildRetimeRequest,
  buildLengthsRequest,
  buildAlignRequest,
  applyAlignedCuts,
  applyRetimedMusic,
 };

 let T=null,ui=null,session=null;
 const task=(b,key)=>{b.dataset.task=key;return b;};

 function install(shared,bridge){T=shared;ui=bridge;}

 function metricRow(k,v){
  const r=ui.el('div','music-metric');
  r.append(ui.el('small','',k),ui.el('strong','',String(v)));
  return r;
 }

 function open(clipOrAssetId=null,initialTab='retime'){
  if(!T||!ui)return;
  T.alone();
  let c=clipOrAssetId?ui.clip(clipOrAssetId):ui.selected();
  if(!c&&clipOrAssetId){
   const found=ui.clips?.().find(x=>x.asset===clipOrAssetId);
   if(found)c=found;
  }
  if(!isAudioClip(c,c&&ui.media(c))){
   const fallback=ui.clips?.().find(x=>isAudioClip(x,ui.media(x)));
   if(fallback)c=fallback;
  }
  const a=c&&ui.media(c);
  if(!isAudioClip(c,a))throw Error('Select a music or audio clip on the timeline first.');

  const picTracks=(ui.data()?.tracks||[]).filter(t=>t.role==='picture');
  const wrap=ui.body();wrap.classList.add('tool-sheet','music-sheet');
  const s={
   wrap,
   clipId:c.id,
   assetId:a.id,
   tab:initialTab==='align'?'align':'retime',
   targetSeconds:String(Math.max(5,Math.round(Number(a.duration||16)*2/3))),
   wholePhrasesOnly:false,
   maxSpeedPercent:0.5,
   toleranceSeconds:0.5,
   crossfadeMs:60,
   lengthsBusy:false,
   lengthsRes:null,
   retimeErr:'',
   alignTrackId:picTracks[0]?.id||'',
   snapTo:'beats',
   limitMs:200,
   protectDialogue:true,
   lockedIds:new Set(),
   alignBusy:false,
   alignRes:null,
   alignErr:'',
   undoAt:-1,
   audioUrl:'',
   audioJobId:'',
   addMarkersOnApply:false,
   drawn:'',
   line:null,time:null,meter:null,goFront:null,
  };
  session=s;
  const cleanup=()=>{if(session===s)session=null;};

  const latestBeats=()=>T.of(BEATS_TOOL,s.assetId).findLast(j=>j.status==='done'&&j.result?.steady_beat);
  const latestRetime=()=>T.of(RETIME_TOOL,s.assetId).findLast(j=>j.status==='done');

  const ensureAudioUrl=job=>{
   if(!job?.id||s.audioJobId===job.id)return;
   s.audioJobId=job.id;s.audioUrl='';
   T.ask('look',{id:job.id,index:0},T.who()).then(res=>{
    if(session!==s||!res?.path||s.audioJobId!==job.id)return;
    s.audioUrl=ui.source(res.path);
    const el=wrap.querySelector('.music-audio');
    if(el&&el.src!==s.audioUrl)el.src=s.audioUrl;
   }).catch(()=>{});
  };

  const runFindBeats=()=>{
   const cNow=ui.clip(s.clipId),aNow=cNow&&ui.media(cNow);
   if(!isAudioClip(cNow,aNow))return;
   s.retimeErr='';
   return T.start(BEATS_TOOL,aNow.id,{
    tool:BEATS_TOOL,
    media:{id:aNow.id,grant:aNow.grant||'',size:aNow.size??null,modified:aNow.modified||null},
    settings:{audio_track:cNow.audioTrack||0},
   });
  };

  const runFindLengths=async()=>{
   const cNow=ui.clip(s.clipId),aNow=cNow&&ui.media(cNow);
   const bJob=latestBeats();
   s.lengthsBusy=true;s.retimeErr='';draw();
   try{
    const req=buildLengthsRequest(cNow,aNow,{
     beatsJobId:bJob?.id||null,
     wholePhrasesOnly:s.wholePhrasesOnly,
    });
    s.lengthsRes=await T.ask('music-lengths',req,T.who());
   }catch(e){
    s.retimeErr=String(e.message||e);
   }finally{
    if(session===s){s.lengthsBusy=false;draw();}
   }
  };

  const runRetime=()=>{
   const cNow=ui.clip(s.clipId),aNow=cNow&&ui.media(cNow);
   const bJob=latestBeats();
   try{
    const req=buildRetimeRequest(cNow,aNow,{
     seconds:Number(s.targetSeconds),
     beatsJobId:bJob?.id||null,
     wholePhrasesOnly:s.wholePhrasesOnly,
     maxSpeedPercent:s.maxSpeedPercent,
     toleranceSeconds:s.toleranceSeconds,
     crossfadeMs:s.crossfadeMs,
    });
    s.retimeErr='';
    return T.start(RETIME_TOOL,aNow.id,req);
   }catch(e){
    s.retimeErr=String(e.message||e);draw();
   }
  };

  const applyRetime=async job=>{
   try{
    const res=await T.ask('look',{id:job.id,index:0},T.who());
    if(!res?.path)throw Error('Could not open fitted music file.');
    const asset=await ui.importFile(res.path);
    ui.edit('Fit music to length',d=>applyRetimedMusic(d,s.clipId,asset,s.addMarkersOnApply,job.result?.beats,movieModel));
    s.undoAt=ui.revision();
    toast('Replaced music clip · Ctrl+Z to undo');
    draw();
   }catch(e){s.retimeErr=String(e.message||e);draw();}
  };

  const saveRetime=async job=>{
   try{
    const res=await T.ask('save',{id:job.id,index:0},T.who());
    if(res?.saved)toast('Saved fitted music WAV');
   }catch(e){s.retimeErr=String(e.message||e);draw();}
  };

  const runAlignPreview=async()=>{
   const data=ui.data();
   const fps=ui.fps();
   const cNow=ui.clip(s.clipId),aNow=cNow&&ui.media(cNow);
   const bJob=(aNow?.id&&aNow.id!==s.assetId?latestRetime():null)||latestBeats()||latestRetime();
   const cuts=extractPictureCuts(data,s.alignTrackId,fps);
   const dialogue=extractDialogueRanges(data,fps);
   s.alignBusy=true;s.alignErr='';draw();
   try{
    const req=buildAlignRequest(cuts,cNow,aNow,{
     beatsJobId:bJob?.id||null,
     fps:data?.rate||'30',
     fpsNum:fps,
     snapTo:s.snapTo,
     limitMs:s.limitMs,
     protectDialogue:s.protectDialogue,
     protectedRanges:dialogue,
     lockedIds:s.lockedIds,
    });
    s.alignRes=await T.ask('music-align',req,T.who());
   }catch(e){
    s.alignErr=String(e.message||e);
   }finally{
    if(session===s){s.alignBusy=false;draw();}
   }
  };

  const applyAlign=()=>{
   if(!s.alignRes?.changes?.length)return;
   let stats={applied:0,skipped:0};
   ui.edit('Align cuts to beats',d=>{
    stats=applyAlignedCuts(d,s.alignRes.changes,s.alignTrackId,movieModel);
   });
   s.undoAt=ui.revision();
   s.alignRes=null;
   toast('Aligned '+stats.applied+' cut'+(stats.applied===1?'':'s')+(stats.skipped?' · '+stats.skipped+' lacked handles':'')+' · Ctrl+Z to undo');
   draw();
  };

  const drawBusy=(tool,label)=>{
   const box=ui.el('div','tool-busy');
   s.line=ui.el('p','tool-line strong');ui.attr(s.line,'role','status');
   s.time=ui.el('p','tool-line');
   s.meter=ui.el('progress');s.meter.max=1;ui.attr(s.meter,'aria-label',label+' progress');
   s.goFront=ui.btn('Show it','list',()=>{const f=T.progress(tool,s.assetId).front;if(f)return T.reveal(f);},'Show it');
   box.append(
    s.line,s.meter,s.time,
    ui.row(task(ui.btn('Cancel','close',()=>T.stop(tool,s.assetId),'Cancel'),'stop'),s.goFront),
    ui.el('p','tool-line small','You can close this and keep editing.'),
   );
   wrap.append(box);
  };

  const draw=()=>{
   if(!wrap.isConnected){cleanup();return;}
   const clip=ui.clip(s.clipId),asset=clip&&ui.media(clip);
   const data=ui.data();
   const bJob=latestBeats();
   const bBusy=T.busy(BEATS_TOOL,s.assetId);
   const rJob=latestRetime();
   const rBusy=T.busy(RETIME_TOOL,s.assetId);
   const rLast=T.latest(RETIME_TOOL,s.assetId);
   const activeTool=bBusy?BEATS_TOOL:rBusy?RETIME_TOOL:null;
   const startErr=T.problem(RETIME_TOOL,s.assetId)||T.problem(BEATS_TOOL,s.assetId);

   const sig=JSON.stringify([
    s.tab,s.targetSeconds,s.wholePhrasesOnly,s.maxSpeedPercent,s.toleranceSeconds,s.crossfadeMs,
    s.lengthsBusy,s.lengthsRes?.bars,s.lengthsRes?.lengths?.length,s.retimeErr,
    s.alignTrackId,s.snapTo,s.limitMs,s.protectDialogue,[...s.lockedIds],s.alignBusy,
    s.alignRes?.moved,s.alignRes?.changes?.length,s.alignErr,s.addMarkersOnApply,
    bJob?.id,bBusy,rJob?.id,rBusy,rLast?.id,rLast?.status,startErr,s.undoAt===ui.revision(),
    data?.clips?.length,
   ]);
   if(s.drawn!==sig){
    const held=wrap.contains(document.activeElement)?document.activeElement:null;
    const key=held?.dataset.task,first=!s.drawn;
    s.drawn=sig;wrap.replaceChildren();s.line=null;

    const modes=ui.el('div','movie-segments music-modes');
    const rBtn=task(ui.btn('Fit length tab',null,()=>{s.tab='retime';draw();},'Fit length'),'mode-retime');
    const aBtn=task(ui.btn('Align cuts tab',null,()=>{s.tab='align';draw();},'Align cuts'),'mode-align');
    ui.attr(rBtn,'aria-pressed',s.tab==='retime');
    ui.attr(aBtn,'aria-pressed',s.tab==='align');
    modes.append(rBtn,aBtn);
    wrap.append(modes);

    if(!clip||!asset){
     wrap.append(ui.el('p','muted','Select a music or audio clip to fit its length or align cuts.'));
     return;
    }

    // Shared Beat Grid banner.
    const banner=ui.el('div','music-banner');
    if(bJob){
     const bpm=bJob.result?.tempo?.[0]?.bpm;
     const nBeats=bJob.result?.beats?.length||0;
     banner.append(
      ui.el('strong','',bpm?Math.round(bpm)+' BPM':'Beat grid ready'),
      ui.el('span','music-badge ok',nBeats+' beats'),
     );
    }else if(bBusy){
     banner.append(ui.el('span','muted','Finding beats…'));
    }else{
     banner.append(
      ui.el('span','muted','No beat grid yet'),
      task(ui.btn('Find beats first','music',runFindBeats,'Find beats',''),'music-find-beats'),
     );
    }
    wrap.append(banner);

    if(bBusy){
     drawBusy(BEATS_TOOL,'Beat detection');
    }

    if(s.tab==='retime'){
     const form=ui.el('div','music-form');
     const tRow=ui.el('div','music-target-row');
     const tIn=task(ui.el('input'),'music-target-seconds');
     tIn.type='number';tIn.min='5';tIn.max='7200';tIn.step='0.5';tIn.value=s.targetSeconds;
     tIn.oninput=()=>{s.targetSeconds=tIn.value;};
     const matchBtn=task(ui.btn('Match timeline length',null,()=>{
      const endF=(data?.clips||[]).filter(x=>['video','image'].includes(x.kind)).reduce((m,x)=>Math.max(m,x.at+x.n),0);
      if(endF>0){s.targetSeconds=String(Math.max(5,round2(endF/ui.fps())));draw();}
     },'Match cut','music-chip'),'music-match-timeline');
     tRow.append(tIn,matchBtn);
     form.append(ui.field('Target (s)',tRow));

     const lenBtn=task(ui.btn('Find clean lengths','search',runFindLengths,s.lengthsBusy?'Checking…':'Find clean lengths',''),'music-find-lengths');
     lenBtn.disabled=s.lengthsBusy||rBusy;
     form.append(ui.row(lenBtn));

     if(s.lengthsRes?.lengths?.length){
      const chips=ui.el('div','music-chips');
      s.lengthsRes.lengths.slice(0,10).forEach((l,idx)=>{
       const label=l.seconds.toFixed(1)+' s'+(l.joins===0?' · orig':' · '+l.joins+'j');
       const b=task(ui.btn('Set target to '+l.seconds.toFixed(1)+' seconds',null,()=>{
        s.targetSeconds=String(l.seconds);draw();
       },label,'music-chip'+(Math.abs(Number(s.targetSeconds)-l.seconds)<0.1?' active':'')),'music-length-chip-'+idx);
       chips.append(b);
      });
      form.append(chips);
     }

     const more=ui.el('details','tool-more');more.append(ui.el('summary','','Options'));
     const wpLbl=ui.el('label','tool-place'),wpCb=ui.el('input');
     wpCb.type='checkbox';wpCb.checked=s.wholePhrasesOnly;wpCb.onchange=()=>{s.wholePhrasesOnly=wpCb.checked;draw();};
     wpLbl.append(wpCb,ui.el('span','','Whole phrases only'));more.append(wpLbl);
     const spIn=ui.el('input');spIn.type='number';spIn.min='0';spIn.max='3';spIn.step='0.1';spIn.value=String(s.maxSpeedPercent);
     spIn.oninput=()=>{s.maxSpeedPercent=Number(spIn.value);};
     more.append(ui.field('Speed %',spIn));
     const tolIn=ui.el('input');tolIn.type='number';tolIn.min='0.01';tolIn.max='30';tolIn.step='0.1';tolIn.value=String(s.toleranceSeconds);
     tolIn.oninput=()=>{s.toleranceSeconds=Number(tolIn.value);};
     more.append(ui.field('Tol (s)',tolIn));
     const cfIn=ui.el('input');cfIn.type='number';cfIn.min='5';cfIn.max='400';cfIn.step='5';cfIn.value=String(s.crossfadeMs);
     cfIn.oninput=()=>{s.crossfadeMs=Number(cfIn.value);};
     more.append(ui.field('Fade (ms)',cfIn));
     form.append(more);
     wrap.append(form);

     if(rBusy){
      drawBusy(RETIME_TOOL,'Music fitting');
     }else{
      const go=task(ui.btn('Fit music to length','music',runRetime,rJob?'Fit again':'Fit music to length',rJob?'':'commit'),'retime-music');
      go.disabled=bBusy;
      const actRow=ui.row(go);
      if(s.undoAt===ui.revision())actRow.append(task(ui.btn('Undo','back',()=>{ui.undo();draw();},'Undo'),'undo-music'));
      wrap.append(actRow);
     }

     if(!rBusy&&(s.retimeErr||startErr||rLast&&rLast!==rJob&&rLast.status!=='done')){
      const msg=s.retimeErr||startErr||(rLast?.status==='cancelled'?'Cancelled. Nothing was changed.':rLast?.error||'Could not fit music.');
      const p=ui.el('p','tool-line strong',msg);ui.attr(p,'role','status');wrap.append(p);
     }

     if(rJob&&!rBusy){
      ensureAudioUrl(rJob);
      const r=rJob.result;
      const card=ui.el('div','music-card');
      const head=ui.el('div','music-card-head');
      head.append(
       ui.el('strong','','Fitted · '+Number(r.seconds||0).toFixed(1)+' s'),
       ui.el('span','music-badge '+(r.clean?'ok':'warn'),r.clean?'Clean':'Review joins'),
      );
      card.append(head);

      const metrics=ui.el('div','music-metrics');
      metrics.append(metricRow('Original',Number(r.source_seconds||0).toFixed(1)+' s'));
      metrics.append(metricRow('Fitted',Number(r.seconds||0).toFixed(1)+' s'));
      metrics.append(metricRow('Speed',(Number(r.speed_change_percent||0)>=0?'+':'')+Number(r.speed_change_percent||0).toFixed(2)+'%'));
      metrics.append(metricRow('Joins',String(r.joins?.length||0)));
      metrics.append(metricRow('Beat error',Number(r.largest_beat_error_ms||0).toFixed(1)+' ms'));
      card.append(metrics);

      const audio=ui.el('audio','music-audio');
      audio.controls=true;audio.preload='metadata';
      if(s.audioUrl)audio.src=s.audioUrl;
      card.append(audio);

      if(r.joins?.length){
       const jChips=ui.el('div','music-chips');
       r.joins.slice(0,8).forEach((j,idx)=>{
        const jb=ui.btn('Audition join '+(idx+1),'play',()=>{
         if(audio.src){audio.currentTime=Math.max(0,Number(j.at||0)-1.5);audio.play().catch(()=>{});}
        },'Join '+(idx+1)+' · '+clock(j.at),'music-chip');
        jChips.append(jb);
       });
       card.append(jChips);
      }

      if(r.notes?.length){
       const ul=ui.el('ul','tool-list');
       for(const n of r.notes)ul.append(ui.el('li','',n));
       card.append(ul);
      }

      const mkLbl=ui.el('label','tool-place'),mkCb=ui.el('input');
      mkCb.type='checkbox';mkCb.checked=s.addMarkersOnApply;mkCb.onchange=()=>{s.addMarkersOnApply=mkCb.checked;};
      mkLbl.append(mkCb,ui.el('span','','Add beat markers'));
      card.append(mkLbl);

      card.append(ui.row(
       task(ui.btn('Replace music clip','music',()=>applyRetime(rJob),'Replace clip','commit'),'apply-retimed-music'),
       task(ui.btn('Save WAV','export',()=>saveRetime(rJob),'Save WAV'),'save-retimed-music'),
      ));
      wrap.append(card);
     }
    }else{
     // Align cuts tab.
     const pTracks=(data?.tracks||[]).filter(t=>t.role==='picture');
     const dialogue=extractDialogueRanges(data,ui.fps());
     const form=ui.el('div','music-form');
     if(pTracks.length){
      form.append(ui.field('Picture',task(ui.choice('Picture track',pTracks.map(t=>[t.id,t.name]),s.alignTrackId,v=>{s.alignTrackId=v;s.alignRes=null;draw();}),'music-align-track')));
     }
     form.append(ui.field('Snap to',task(ui.choice('Snap mode',SNAP_MODES,s.snapTo,v=>{s.snapTo=v;draw();}),'music-snap-to')));
     const lmIn=task(ui.el('input'),'music-limit-ms');
     lmIn.type='number';lmIn.min='0';lmIn.max='5000';lmIn.step='10';lmIn.value=String(s.limitMs);
     lmIn.oninput=()=>{s.limitMs=Number(lmIn.value);};
     form.append(ui.field('Max shift',lmIn));

     const pdLbl=ui.el('label','tool-place'),pdCb=task(ui.el('input'),'music-protect-dialogue');
     pdCb.type='checkbox';pdCb.checked=s.protectDialogue;pdCb.onchange=()=>{s.protectDialogue=pdCb.checked;draw();};
     pdLbl.append(pdCb,ui.el('span','','Protect dialogue ('+dialogue.length+' range'+(dialogue.length===1?'':'s')+')'));
     form.append(pdLbl);

     const go=task(ui.btn('Preview beat alignment','search',runAlignPreview,s.alignBusy?'Checking…':'Preview alignment','commit'),'music-align-preview');
     go.disabled=s.alignBusy||bBusy||!pTracks.length;
     const actRow=ui.row(go);
     if(s.undoAt===ui.revision())actRow.append(task(ui.btn('Undo','back',()=>{ui.undo();draw();},'Undo'),'undo-music'));
     form.append(actRow);
     wrap.append(form);

     if(s.alignErr){
      const p=ui.el('p','tool-line strong',s.alignErr);ui.attr(p,'role','status');wrap.append(p);
     }

     if(s.alignRes){
      const ar=s.alignRes;
      const card=ui.el('div','music-card');
      const head=ui.el('div','music-card-head');
      head.append(ui.el('strong','','Alignment preview'),ui.el('span','music-badge',ar.moved+' to move'));
      card.append(head);

      const metrics=ui.el('div','music-metrics');
      metrics.append(metricRow('Moved',ar.moved));
      metrics.append(metricRow('On beat',ar.on_beat));
      metrics.append(metricRow('Kept alone',ar.left_alone));
      metrics.append(metricRow('Protected',ar.protected_ranges));
      card.append(metrics);

      const list=ui.el('div','music-cuts');
      (ar.changes||[]).forEach((ch,i)=>{
       const rowEl=ui.el('div','music-cut-row');
       const locked=s.lockedIds.has(ch.id);
       const delta=ch.moved?((ch.shift_ms>0?'+':'')+Math.round(ch.shift_ms)+' ms'):(ch.reason||'unchanged');
       const jump=ui.btn('Jump to cut '+(i+1),null,()=>{
        ui.showAt(Math.round(Number(ch.before)*ui.fps()),true);
       },clock(ch.before),'music-cut-jump');
       const badge=ui.el('span','music-badge '+(ch.moved?'ok':ch.reason==='locked'?'':'warn'),delta);
       const lockBtn=task(ui.btn(locked?'Unlock cut':'Lock cut',null,()=>{
        if(s.lockedIds.has(ch.id))s.lockedIds.delete(ch.id);else s.lockedIds.add(ch.id);
        void runAlignPreview();
       },locked?'Unlock':'Lock','music-chip'),'lock-cut-'+i);
       rowEl.append(jump,badge,lockBtn);
       list.append(rowEl);
      });
      card.append(list);

      const apBtn=task(ui.btn('Apply aligned cuts','check',applyAlign,'Apply '+ar.moved+' cut'+(ar.moved===1?'':'s'),'commit'),'apply-aligned-cuts');
      apBtn.disabled=ar.moved===0;
      card.append(ui.row(apBtn));
      wrap.append(card);
     }
    }

    if(held)((key&&wrap.querySelector('[data-task="'+key+'"]'))||wrap.querySelector('button:not([hidden]):not(:disabled)'))?.focus({preventScroll:true});
    else if(first)wrap.parentElement.scrollTop=0;
   }

   if(s.line&&activeTool){
    const p=T.progress(activeTool,s.assetId);
    if(s.line.textContent!==p.line)s.line.textContent=p.line;
    s.time.textContent=p.time;s.time.hidden=!p.time;
    s.goFront.hidden=!p.front;
    s.meter.hidden=p.value==null;if(p.value!=null)s.meter.value=p.value;
   }
  };

  s.draw=draw;
  ui.panel('music-assist','Music',wrap,cleanup);
  draw();
  T.look().then(()=>{if(session===s)draw();}).catch(()=>{});
 }

 function openHere(tab='retime'){
  const list=[ui.selected(),...ui.under()].filter(Boolean);
  const c=list.find(x=>isAudioClip(x,ui.media(x)))||ui.clips?.().find(x=>isAudioClip(x,ui.media(x)));
  if(!c)throw Error('Select a music or audio clip on the timeline first.');
  ui.select(c.id);
  return open(c.id,tab);
 }

 const shows=(subject,tool)=>!!(session?.wrap.isConnected&&session.assetId===subject&&[RETIME_TOOL,BEATS_TOOL].includes(tool));
 const draw=()=>{session?.draw?.();};
 const edited=()=>{session?.draw?.();};
 const reset=()=>{session=null;};
 const keys=()=>false;

 return {install,open,openHere,shows,draw,edited,reset,keys,model};
})();
if(typeof module!=='undefined'&&module.exports)module.exports=musicAssist;
