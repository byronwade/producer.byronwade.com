'use strict';
// Offline video stabilization and technical take checks via media-steady.
// Nothing on the timeline changes until the person clicks Apply, and every change is a single Undo step.
const steadyAssist=(()=>{
 const M=typeof movieModel!=='undefined'?movieModel:null;
 const TOOLS={stabilize:'stabilize-video',check:'take-check'};
 const FAULT_MARKER_RE=/^(?:Fault|Check): /;
 const STRENGTH_DEFAULTS={
  calm_handheld:{label:'Calm handheld',crop:8,smoothing:0.35},
  steady:{label:'Steady',crop:10,smoothing:0.9},
  glide:{label:'Glide',crop:14,smoothing:1.8},
  locked_off:{label:'Locked off',crop:15,smoothing:null},
 };
 const FAULT_LABELS={
  out_of_focus:'Out of focus',
  overexposed:'Overexposed',
  underexposed:'Underexposed',
  shaky:'Shaky',
  damaged:'Damaged',
  mostly_silent:'Mostly silent',
  silent:'Silent',
  clipped_sound:'Clipped sound',
  no_sound:'No sound',
 };

 const round1=v=>{const r=Math.round((Number(v)||0)*10)/10;return r===0?0:r;};
 const round2=v=>{const r=Math.round((Number(v)||0)*100)/100;return r===0?0:r;};
 const clamp=(n,lo,hi)=>Math.max(lo,Math.min(hi,n));
 const clock=s=>{const n=Math.max(0,Number(s)||0),m=Math.floor(n/60);return m+':'+(n%60).toFixed(1).padStart(4,'0');};
 const mediaPayload=a=>({id:a.id,grant:a.grant||'',size:a.size??null,modified:a.modified||null});

 const isVideoClip=(c,a)=>!!c&&c.kind==='video'&&!!a&&!a.offline&&a.kind==='video'&&c.speed!==0&&!c.reverse;

 function clipRangeSeconds(clip,asset,fps){
  if(!clip||!asset||!(fps>0))return null;
  const speed=clip.speed??1;
  if(!(speed>0)||clip.reverse)return null;
  const start=round2(Math.max(0,Number(clip.src)||0));
  const rawEnd=start+Number(clip.n||0)*speed/fps;
  const dur=Number(asset.duration)||0;
  const end=round2(dur>0?Math.min(dur,rawEnd):rawEnd);
  if(end-start<0.1-1e-6)return null;
  return {start,end};
 }

 function buildStabilizeRequest(clip,asset,opts={},fps=30){
  if(!isVideoClip(clip,asset))throw Error('Select a video clip first.');
  const strength=Object.hasOwn(STRENGTH_DEFAULTS,opts.strength)?opts.strength:'steady';
  const def=STRENGTH_DEFAULTS[strength];
  const settings={
   strength,
   max_crop_percent:round1(clamp(opts.max_crop_percent??def.crop,1,40)),
   steady_rotation:opts.steady_rotation!==false,
   codec:['auto','h264','hevc','prores'].includes(opts.codec)?opts.codec:'auto',
   render:opts.render!==false,
   verify:opts.verify!==false,
  };
  if(strength!=='locked_off'&&opts.smoothing_seconds!==''&&opts.smoothing_seconds!=null&&Number.isFinite(Number(opts.smoothing_seconds))){
   settings.smoothing_seconds=round2(clamp(Number(opts.smoothing_seconds),0.05,6));
  }
  if(opts.rolling_shutter==='auto'||opts.rolling_shutter==='off'){
   settings.rolling_shutter=opts.rolling_shutter;
  }
  if(opts.rangeOnly){
   const r=clipRangeSeconds(clip,asset,fps);
   if(!r)throw Error('This clip range is too short (minimum 0.1 s).');
   settings.start=r.start;settings.end=r.end;
  }
  return {tool:TOOLS.stabilize,media:mediaPayload(asset),settings};
 }

 function buildCheckRequest(clip,asset,opts={},fps=30){
  if(!isVideoClip(clip,asset))throw Error('Select a video clip first.');
  const picture=opts.picture!==false,sound=opts.sound!==false;
  if(!picture&&!sound)throw Error('Choose Picture, Sound, or both to check.');
  const settings={picture,sound};
  for(const [k,lo,hi] of [
   ['blur_px',1,20],
   ['shake_percent',0.5,100],
   ['blown_percent',1,100],
   ['dark_percent',1,60],
  ]){
   if(opts[k]!==''&&opts[k]!=null&&Number.isFinite(Number(opts[k]))){
    settings[k]=round2(clamp(Number(opts[k]),lo,hi));
   }
  }
  if(opts.rangeOnly){
   const r=clipRangeSeconds(clip,asset,fps);
   if(!r)throw Error('This clip range is too short (minimum 0.1 s).');
   settings.start=r.start;settings.end=r.end;
  }
  return {tool:TOOLS.check,media:mediaPayload(asset),settings};
 }

 function stable(v){
  if(Array.isArray(v))return '['+v.map(stable).join(',')+']';
  if(v&&typeof v==='object')return '{'+Object.keys(v).sort().map(k=>JSON.stringify(k)+':'+stable(v[k])).join(',')+'}';
  return JSON.stringify(v);
 }

 const stampMatch=(src,size,mod)=>(size==null||size===src?.size)&&(!mod||String(mod)===String(src?.modified));

 function sameStabilizeJob(job,asset,settings,matchesFn){
  const match=matchesFn||stampMatch;
  if(!job||job.tool!==TOOLS.stabilize||job.subject!==asset?.id)return false;
  if(!match(job.source,asset?.size,asset?.modified))return false;
  return stable(job.asked||{})===stable(settings||{});
 }

 function sameCheckJob(job,asset,settings,matchesFn){
  const match=matchesFn||stampMatch;
  if(!job||job.tool!==TOOLS.check||job.subject!==asset?.id)return false;
  if(!match(job.source,asset?.size,asset?.modified))return false;
  return stable(job.asked||{})===stable(settings||{});
 }

 function applyStabilizedToMovie(data,clipId,stabAsset,opts={}){
  if(!M)throw Error('Movie model unavailable.');
  const clip=M.get(data.clips,clipId);
  M.require(clip&&clip.kind==='video','Select a video clip first.');
  M.require(stabAsset&&stabAsset.path&&!stabAsset.offline,'The stabilized video file could not be opened.');
  let target=data.assets.find(a=>a.path===stabAsset.path&&a.size===stabAsset.size&&String(a.modified)===String(stabAsset.modified));
  if(!target){
   target={...stabAsset,name:(opts.label||'Video')+' · Stabilized'};
   data.assets.push(target);
  }
  const fps=M.rate(data.rate),speed=clip.speed??1;
  const nextSrc=opts.rangeOnly?0:(clip.src||0);
  const maxFrames=Math.floor((target.duration-nextSrc)*fps/speed+0.0001);
  const patch={asset:target.id,src:nextSrc};
  if(maxFrames>=1&&clip.n>maxFrames)patch.n=maxFrames;
  if(clip.audioTrack&&(!target.audio||clip.audioTrack>=target.audio.length))patch.audioTrack=0;
  M.patchClip(data,clip.id,patch);
  M.validate(data);
  return target.id;
 }

 function faultMarkersForClip(clip,checkResult,fps){
  if(!clip||!checkResult||!(fps>0))return [];
  const srcStart=Number(clip.src)||0,speed=clip.speed??1;
  if(!(speed>0)||clip.reverse)return [];
  const cEnd=clip.at+clip.n;
  const seen=new Set(),out=[];
  const push=(items,prefix)=>{
   for(const f of items||[]){
    const sec=Number(f.start);
    if(!Number.isFinite(sec))continue;
    const frame=Math.round(clip.at+(sec-srcStart)*fps/speed);
    if(frame<clip.at||frame>=cEnd)continue;
    const label=prefix+': '+(FAULT_LABELS[f.type]||f.type||'Issue');
    const key=frame+'|'+label;
    if(seen.has(key))continue;
    seen.add(key);out.push({at:frame,name:label});
   }
  };
  push(checkResult.flags,'Fault');
  push(checkResult.unsure,'Check');
  return out.sort((a,b)=>a.at-b.at);
 }

 function applyFaultMarkersToMovie(data,clipId,checkResult,opts={}){
  if(!M)throw Error('Movie model unavailable.');
  const fps=M.rate(data.rate),clip=M.get(data.clips,clipId);
  M.require(clip,'Select a video clip first.');
  const next=faultMarkersForClip(clip,checkResult,fps);
  const cEnd=M.end(clip);
  let removedCount=0;
  let kept=(data.markers||[]).slice();
  if(opts.replaceExisting!==false){
   kept=kept.filter(m=>{
    const hit=m.at>=clip.at&&m.at<cEnd&&FAULT_MARKER_RE.test(m.name||'');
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

 const model={
  TOOLS,FAULT_MARKER_RE,STRENGTH_DEFAULTS,FAULT_LABELS,
  isVideoClip,clipRangeSeconds,buildStabilizeRequest,buildCheckRequest,
  sameStabilizeJob,sameCheckJob,applyStabilizedToMovie,
  faultMarkersForClip,applyFaultMarkersToMovie,
 };

 // --- Live UI panel -----------------------------------------------------------
 let T=null,ui=null,session=null;
 const task=(b,key)=>{b.dataset.task=key;return b;};
 const openJob=j=>['queued','running'].includes(j?.status);

 const savedStab={strength:'steady',max_crop_percent:10,smoothing_seconds:'',rolling_shutter:'auto',steady_rotation:true,codec:'auto',rangeOnly:false};
 const savedCheck={picture:true,sound:true,blur_px:'',shake_percent:'',blown_percent:'',dark_percent:'',rangeOnly:false};

 function install(tools,api){T=tools;ui=api;}

 function metric(label,value){
  const cell=ui.el('div','steady-metric');
  cell.append(ui.el('small','',label),ui.el('strong','',value));
  return cell;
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

 // Synced muted Before / After video preview.
 function makeVideoPreview(origPath,stabJobId){
  let active='stab',disposed=false,vid=null,srcStab='',srcOrig=ui.source(origPath),cur=0;
  let origBtn=null,stabBtn=null;
  function dispose(){
   disposed=true;
   if(vid){vid.onloadedmetadata=null;vid.pause();vid.removeAttribute('src');vid.load();vid=null;}
  }
  async function loadStab(){
   if(srcStab)return srcStab;
   const res=await T.ask('look',{id:stabJobId,index:0},T.who());
   if(disposed)return '';
   srcStab=ui.source(res.path);
   return srcStab;
  }
  async function switchTo(which){
   if(disposed||which===active)return;
   if(vid)cur=vid.currentTime||0;
   active=which;
   ui.attr(origBtn,'aria-pressed',active==='orig');
   ui.attr(stabBtn,'aria-pressed',active==='stab');
   const next=which==='stab'?await loadStab():srcOrig;
   if(disposed||!next||!vid)return;
   const keep=cur;
   vid.onloadedmetadata=()=>{if(!disposed&&vid){vid.currentTime=Math.min(keep,Math.max(0,(vid.duration||keep)-0.05));}};
   vid.src=next;
  }
  function mount(){
   const box=ui.el('div','steady-preview');
   const seg=ui.el('div','movie-segments steady-preview-bar');
   origBtn=task(ui.btn('Original',null,()=>switchTo('orig'),'Original'),'preview-orig');
   stabBtn=task(ui.btn('Stabilized',null,()=>switchTo('stab'),'Stabilized'),'preview-stab');
   ui.attr(origBtn,'aria-pressed',false);ui.attr(stabBtn,'aria-pressed',true);
   seg.append(origBtn,stabBtn);
   vid=ui.el('video','steady-video');
   vid.muted=true;vid.controls=true;vid.playsInline=true;vid.preload='metadata';
   ui.attr(vid,'aria-label','Stabilization preview');
   box.append(seg,vid);
   loadStab().then(url=>{if(!disposed&&vid&&active==='stab'&&url)vid.src=url;}).catch(()=>{});
   return box;
  }
  return {mount,dispose};
 }

 function open(id=null,initialMode='stabilize'){
  if(!ui||!T)return;
  T.keep([],T.who());
  const mode=initialMode==='check'?'check':'stabilize';
  let clipId=id;
  if(!clipId){
   const pick=[ui.selected(),...ui.under()].filter(Boolean).find(c=>isVideoClip(c,ui.media(c)));
   clipId=pick?.id||null;
  }
  const c=clipId?ui.clip(clipId):null,a=c&&ui.media(c);
  if(!isVideoClip(c,a))throw Error('Select a video clip on the timeline first.');

  const wrap=ui.body();wrap.classList.add('tool-sheet','steady-sheet');
  const s={
   wrap,mode,clipId:c.id,assetId:a.id,movie:ui.movie(),mark:T.stamp(a),
   drawn:'',undoAt:null,undoOrigin:null,checkUndoAt:null,preview:null,
   line:null,meter:null,time:null,goFront:null,
  };
  const stopPreview=()=>{if(s.preview){s.preview.dispose();s.preview=null;}};
  const cleanup=()=>{if(session===s)session=null;stopPreview();};
  session=s;

  function currentStabReq(render=true){
   const clip=s.clipId&&ui.clip(s.clipId),asset=clip&&ui.media(clip);
   if(!isVideoClip(clip,asset))return {error:'Select a video clip on the timeline.'};
   return {req:buildStabilizeRequest(clip,asset,{...savedStab,render},ui.fps()),clip,asset};
  }
  function currentCheckReq(){
   const clip=s.clipId&&ui.clip(s.clipId),asset=clip&&ui.media(clip);
   if(!isVideoClip(clip,asset))return {error:'Select a video clip on the timeline.'};
   return {req:buildCheckRequest(clip,asset,savedCheck,ui.fps()),clip,asset};
  }
  function findDoneStab(asset){return asset?T.of(TOOLS.stabilize,asset.id).filter(j=>j.status==='done'&&T.matches(j.source,asset.size,asset.modified)).at(-1)||null:null;}
  function findLastStab(asset){return asset?T.of(TOOLS.stabilize,asset.id).at(-1)||null:null;}
  function findDoneCheck(asset){return asset?T.of(TOOLS.check,asset.id).filter(j=>j.status==='done'&&T.matches(j.source,asset.size,asset.modified)).at(-1)||null:null;}
  function findLastCheck(asset){return asset?T.of(TOOLS.check,asset.id).at(-1)||null:null;}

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

   if(s.mode==='stabilize'&&s.undoOrigin&&s.undoAt!==ui.revision()){
    const cur=s.clipId&&ui.clip(s.clipId);
    if(!cur||ui.media(cur)?.id===s.undoOrigin.assetId){
     s.clipId=s.undoOrigin.clipId;s.assetId=s.undoOrigin.assetId;s.mark=s.undoOrigin.mark;
     s.undoOrigin=null;
    }
   }

   const activeTool=s.mode==='stabilize'?TOOLS.stabilize:TOOLS.check;
   const working=T.busy(activeTool,s.assetId);
   const activeJob=T.latest(activeTool,s.assetId);
   const away=!!(activeJob&&activeJob.elsewhere&&openJob(activeJob));
   const startErr=T.problem(activeTool,s.assetId);

   let payload=null,done=null,last=null;
   try{
    payload=s.mode==='stabilize'?currentStabReq(true):currentCheckReq();
   }catch(e){payload={error:String(e.message||e)};}
   const asset=payload?.asset||ui.asset(s.assetId);
   if(s.mode==='stabilize'){done=findDoneStab(asset);last=findLastStab(asset);}
   else{done=findDoneCheck(asset);last=findLastCheck(asset);}

   const sig=[
    s.mode,s.clipId||'',s.assetId||'',s.undoAt===ui.revision(),s.checkUndoAt===ui.revision(),
    working,away,startErr,done?.id||'',last?.id||'',last?.status||'',
    s.mode==='stabilize'?JSON.stringify(savedStab):JSON.stringify(savedCheck),
    payload?.error||'',
   ].join('|');

   if(s.drawn!==sig){
    const held=wrap.contains(document.activeElement)?document.activeElement:null;
    const key=held?.dataset.task,first=!s.drawn;
    s.drawn=sig;s.line=null;s.meter=null;s.time=null;s.goFront=null;
    stopPreview();
    wrap.replaceChildren();
    const titleEl=document.querySelector('#utility[data-panel=movie-steady-assist] #panelHeader h2');
    if(titleEl)titleEl.textContent=s.mode==='check'?'Check take':'Stabilize video';

    const modes=ui.el('div','movie-segments steady-modes');
    for(const [m,lbl] of [['stabilize','Stabilize'],['check','Check take']]){
     const b=task(ui.btn(lbl,null,()=>{
      if(s.mode===m)return;
      stopPreview();s.mode=m;draw();
     },lbl),'mode-'+m);
     ui.attr(b,'aria-pressed',s.mode===m);
     modes.append(b);
    }
    wrap.append(modes);

    if(s.mode==='stabilize')drawStabilize(payload,done,last,working,away,startErr);
    else drawCheck(payload,done,last,working,away,startErr);

    if(held)((key&&wrap.querySelector('[data-task="'+key+'"]'))||wrap.querySelector('button:not([hidden]):not(:disabled)'))?.focus({preventScroll:true});
    else if(first)wrap.parentElement.scrollTop=0;
   }

   if(s.line){
    const p=away?{line:'Another Studio window is working on this.',time:'',value:null,front:null}:T.progress(activeTool,s.assetId);
    if(s.line.textContent!==p.line)s.line.textContent=p.line;
    s.time.textContent=p.time;s.time.hidden=!p.time;
    s.goFront.hidden=!p.front;
    s.meter.hidden=p.value==null;if(p.value!=null)s.meter.value=p.value;
   }
  };

  function drawStabilize(payload,done,last,working,away,startErr){
   const form=ui.el('div','steady-form');
   if(payload.error&&!done){
    form.append(ui.el('p','tool-line',payload.error));
   }else{
    form.append(ui.field('Strength',task(ui.choice('Strength',Object.entries(STRENGTH_DEFAULTS).map(([k,v])=>[k,v.label]),savedStab.strength,v=>{
     savedStab.strength=v;savedStab.max_crop_percent=STRENGTH_DEFAULTS[v].crop;
     if(v==='locked_off')savedStab.smoothing_seconds='';
     draw();
    }),'steady-strength')));

    const cropRow=ui.el('label','movie-slider'),crop=task(ui.el('input'),'steady-crop'),out=ui.el('output');
    crop.type='range';crop.min='1';crop.max='25';crop.step='1';crop.value=String(Math.round(savedStab.max_crop_percent));
    ui.attr(crop,'aria-label','Maximum crop percent');
    const showCrop=()=>{out.textContent=crop.value+'%';ui.attr(crop,'aria-valuetext',out.textContent);};
    crop.oninput=()=>{showCrop();savedStab.max_crop_percent=Number(crop.value);};
    crop.onchange=()=>draw();
    showCrop();cropRow.append(ui.el('span','','Max crop'),crop,out);
    form.append(cropRow);

    const more=ui.el('details','tool-more');more.append(ui.el('summary','','Options'));
    const smIn=ui.el('input');smIn.type='number';smIn.min='0.05';smIn.max='6';smIn.step='0.05';
    smIn.disabled=savedStab.strength==='locked_off';
    smIn.placeholder=savedStab.strength==='locked_off'?'Locked off':String(STRENGTH_DEFAULTS[savedStab.strength].smoothing);
    smIn.value=savedStab.smoothing_seconds;
    smIn.onchange=()=>{savedStab.smoothing_seconds=smIn.value;draw();};
    more.append(ui.field('Smoothing (s)',smIn));
    more.append(ui.field('Rolling shutter',task(ui.choice('Rolling shutter',[['auto','Auto'],['off','Off']],savedStab.rolling_shutter,v=>{savedStab.rolling_shutter=v;draw();}),'steady-shutter')));
    more.append(ui.field('Codec',task(ui.choice('Output codec',[['auto','Auto'],['h264','H.264'],['hevc','HEVC'],['prores','ProRes']],savedStab.codec,v=>{savedStab.codec=v;draw();}),'steady-codec')));
    const addCb=(lbl,val,fn,key)=>{
     const l=ui.el('label','tool-place'),cb=task(ui.el('input'),key);cb.type='checkbox';cb.checked=val;
     cb.onchange=()=>{fn(cb.checked);draw();};l.append(cb,ui.el('span','',lbl));more.append(l);
    };
    addCb('Steady rotation',savedStab.steady_rotation,v=>{savedStab.steady_rotation=v;},'steady-rot');
    addCb('Clip range only',savedStab.rangeOnly,v=>{savedStab.rangeOnly=v;},'steady-range');
    form.append(more);
   }
   wrap.append(form);

   const runStab=render=>{
    const p=currentStabReq(render);
    if(p.error)throw Error(p.error);
    return T.start(TOOLS.stabilize,p.asset.id,p.req);
   };
   if(working){
    drawBusy(TOOLS.stabilize,s.assetId,'Stabilize video',away);
   }else{
    const goLabel=done?'Stabilize again':'Stabilize clip';
    const goBtn=task(ui.btn(goLabel,'video',()=>runStab(true),goLabel,done?'':'commit'),'analyze-stabilize');
    const measureBtn=task(ui.btn('Measure only','controls',()=>runStab(false),'Measure only'),'measure-stabilize');
    goBtn.disabled=measureBtn.disabled=!!payload.error;
    const row=ui.row(goBtn,measureBtn);
    if(s.undoAt===ui.revision())row.append(task(ui.btn('Undo','back',()=>{ui.undo();draw();},'Undo'),'undo-stabilize'));
    wrap.append(row);
   }

   if(!working&&(startErr||last&&last!==done&&last.status!=='done')){
    const text=startErr||(last.status==='cancelled'?'Cancelled. Nothing was changed.':last.error||'This did not finish.');
    const p=ui.el('p','tool-line strong',text);ui.attr(p,'role','status');wrap.append(p);
   }

   if(done&&!working){
    const r=done.result,card=ui.el('div','steady-card');
    const hasFile=(r.files?.length||0)>0;
    const head=ui.el('div','steady-card-head');
    head.append(ui.el('span','steady-badge',hasFile?'Stabilized':'Measured'));
    if(r.size?.length===2)head.append(ui.el('span','steady-meta',r.size[0]+'×'+r.size[1]+' · '+round1(r.fps)+' fps'));
    card.append(head);

    const metrics=ui.el('div','steady-metrics');
    if(r.jitter_before_px!=null){
     let shakeVal=round1(r.jitter_before_px)+' px';
     if(r.jitter_after_px!=null){
      const pct=r.jitter_before_px>0?Math.round((1-r.jitter_after_px/r.jitter_before_px)*100):0;
      shakeVal=round1(r.jitter_before_px)+' → '+round1(r.jitter_after_px)+' px'+(pct>0?' (−'+pct+'%)':'');
     }
     metrics.append(metric('Shake',shakeVal));
    }
    if(r.crop_percent!=null){
     const kept=r.kept_pixels?.length===2?' ('+Math.round(r.kept_pixels[0])+'×'+Math.round(r.kept_pixels[1])+')':'';
     metrics.append(metric('Crop',round1(r.crop_percent)+'%'+kept));
    }
    if(r.rolling_shutter?.corrected!=null){
     metrics.append(metric('Rolling shutter',r.rolling_shutter.corrected>0?Math.round(r.rolling_shutter.corrected*100)+'%':'Off'));
    }
    if(r.codec)metrics.append(metric('Output',r.codec.toUpperCase()+(r.sound?' · '+r.sound:'')));
    card.append(metrics);

    if(hasFile&&payload?.asset?.path){
     s.preview=makeVideoPreview(payload.asset.path,done.id);
     card.append(s.preview.mount());
    }
    if(r.notes?.length){
     const ul=ui.el('ul','tool-list');
     for(const n of r.notes)ul.append(ui.el('li','',n));
     card.append(ul);
    }

    const actions=ui.el('div','color-actions');
    if(hasFile){
     const aRow=ui.row(task(ui.btn('Apply to clip','check',async()=>{
      if(ui.movie()!==s.movie)throw Error('This movie changed. Open Stabilize video again.');
      const cur=ui.clip(s.clipId),curAsset=cur&&ui.media(cur);
      if(!cur||!curAsset||T.stamp(curAsset)!==s.mark)throw Error('This clip changed. Stabilize it again.');
      const res=await T.ask('look',{id:done.id,index:0},T.who());
      const stabAsset=await ui.importFile(res.path);
      stopPreview();
      s.undoOrigin={clipId:s.clipId,assetId:s.assetId,mark:s.mark};
      const rangeOnly=done.asked?.start!=null||done.asked?.end!=null;
      let nextAssetId=s.assetId;
      ui.edit('Stabilize clip',d=>{
       nextAssetId=applyStabilizedToMovie(d,s.clipId,stabAsset,{rangeOnly,label:cur.name||curAsset.name||'Video'});
      });
      s.undoAt=ui.revision();s.assetId=nextAssetId;
      const nc=ui.clip(s.clipId),na=nc&&ui.media(nc);
      if(na)s.mark=T.stamp(na);
      toast('Applied stabilized video · Ctrl+Z to undo');
      draw();
     },'Apply to clip','commit'),'apply-stabilize'));
     aRow.append(task(ui.btn('Save copy','export',async()=>{
      if((await T.ask('save',{id:done.id,index:0},T.who())).saved)toast('Saved stabilized video');
     },'Save copy'),'save-stabilized'));
     actions.append(aRow);
     actions.append(twoStepRemove('remove-stabilize',done,()=>draw()));
    }
    card.append(actions);
    wrap.append(card);
   }
  }

  function drawCheck(payload,done,last,working,away,startErr){
   const form=ui.el('div','steady-form');
   if(payload.error&&!done){
    form.append(ui.el('p','tool-line',payload.error));
   }else{
    const checks=ui.el('div','color-checks');
    const addCb=(lbl,val,fn,key)=>{
     const l=ui.el('label','tool-place'),cb=task(ui.el('input'),key);cb.type='checkbox';cb.checked=val;
     cb.onchange=()=>{fn(cb.checked);draw();};l.append(cb,ui.el('span','',lbl));checks.append(l);
    };
    addCb('Picture',savedCheck.picture,v=>{savedCheck.picture=v;},'check-picture');
    addCb('Sound',savedCheck.sound,v=>{savedCheck.sound=v;},'check-sound');
    form.append(checks);

    const more=ui.el('details','tool-more');more.append(ui.el('summary','','Thresholds'));
    for(const [k,lbl,lo,hi,ph] of [
     ['blur_px','Blur limit (px)',1,20,'2.4'],
     ['shake_percent','Shake limit (%/s)',0.5,100,'6'],
     ['blown_percent','Blown white (%)',1,100,'12'],
     ['dark_percent','Darkness (%)',1,60,'18'],
    ]){
     const inp=ui.el('input');inp.type='number';inp.min=String(lo);inp.max=String(hi);inp.step='0.5';inp.placeholder=ph;inp.value=savedCheck[k];
     inp.onchange=()=>{savedCheck[k]=inp.value;draw();};
     more.append(ui.field(lbl,inp));
    }
    const rLbl=ui.el('label','tool-place'),rCb=task(ui.el('input'),'check-range');rCb.type='checkbox';rCb.checked=savedCheck.rangeOnly;
    rCb.onchange=()=>{savedCheck.rangeOnly=rCb.checked;draw();};
    rLbl.append(rCb,ui.el('span','','Clip range only'));more.append(rLbl);
    form.append(more);
   }
   wrap.append(form);

   const runCheck=()=>{
    const p=currentCheckReq();
    if(p.error)throw Error(p.error);
    return T.start(TOOLS.check,p.asset.id,p.req);
   };
   if(working){
    drawBusy(TOOLS.check,s.assetId,'Check take',away);
   }else{
    const goLabel=done?'Check again':'Check take';
    const goBtn=task(ui.btn(goLabel,'check',runCheck,goLabel,done?'':'commit'),'analyze-check');
    goBtn.disabled=!!payload.error;
    const row=ui.row(goBtn);
    if(s.checkUndoAt===ui.revision())row.append(task(ui.btn('Undo','back',()=>{ui.undo();draw();},'Undo'),'undo-check'));
    wrap.append(row);
   }

   if(!working&&(startErr||last&&last!==done&&last.status!=='done')){
    const text=startErr||(last.status==='cancelled'?'Cancelled. Nothing was changed.':last.error||'This did not finish.');
    const p=ui.el('p','tool-line strong',text);ui.attr(p,'role','status');wrap.append(p);
   }

   if(done&&!working){
    const r=done.result,card=ui.el('div','steady-card');
    const nFlags=r.flags?.length||0,nUnsure=r.unsure?.length||0;
    const verdict=r.passed===true?'No faults found':r.passed===null?'Needs a look':nFlags+(nFlags===1?' fault':' faults')+' found';
    const head=ui.el('div','steady-card-head');
    head.append(ui.el('span','steady-badge'+(r.passed===true?'':' warn'),verdict));
    head.append(ui.el('span','steady-meta',clock(r.duration||0)));
    card.append(head);

    if(r.picture){
     const pm=r.picture,metrics=ui.el('div','steady-metrics');
     if(pm.sharpest_blur_px!=null)metrics.append(metric('Blur',round1(pm.sharpest_blur_px)+' px'));
     if(pm.shake_percent_per_second!=null)metrics.append(metric('Shake',round1(pm.shake_percent_per_second)+'%/s'));
     if(pm.brightest_percent!=null)metrics.append(metric('Brightest',round1(pm.brightest_percent)+'%'));
     if(r.sound?.[0]?.typical_level_db!=null)metrics.append(metric('Sound',round1(r.sound[0].typical_level_db)+' dB'));
     card.append(metrics);
    }

    const all=[...(r.flags||[]).map(f=>({f,sure:true})),...(r.unsure||[]).map(f=>({f,sure:false}))];
    if(all.length){
     const list=ui.el('div','steady-findings');
     all.forEach((item,i)=>{
      const f=item.f,lbl=(item.sure?'':'Check: ')+(FAULT_LABELS[f.type]||f.type)+' · '+clock(f.start)+'–'+clock(f.end);
      const b=task(ui.btn(lbl,null,()=>{
       const clip=ui.clip(s.clipId);
       if(!clip)return;
       const frame=Math.round(clip.at+(Number(f.start)-(clip.src||0))*ui.fps()/(clip.speed??1));
       ui.showAt(clamp(frame,clip.at,Math.max(clip.at,M.end(clip)-1)),true);
      },lbl,'steady-finding'+(item.sure?'':' unsure')),'finding-'+i);
      if(f.reason)b.title=f.reason;
      list.append(b);
     });
     card.append(list);
    }

    if((r.flags||[]).some(f=>f.type==='shaky')){
     card.append(ui.row(task(ui.btn('Stabilize this clip','video',()=>{
      s.mode='stabilize';draw();
     },'Stabilize this clip','commit'),'jump-stabilize')));
    }

    if(all.length){
     card.append(ui.row(task(ui.btn('Add fault markers','mark',()=>{
      let outcome=null;
      ui.edit('Add fault markers',d=>{outcome=applyFaultMarkersToMovie(d,s.clipId,r,{replaceExisting:true});});
      s.checkUndoAt=ui.revision();
      toast('Added '+outcome.addedCount+' fault marker'+(outcome.addedCount===1?'':'s')+' · Ctrl+Z to undo');
      draw();
     },'Add fault markers'),'apply-check-markers')));
    }

    // Mandatory limits note beside every picture check, including passes.
    if(r.limits?.length){
     for(const lim of r.limits)card.append(ui.el('p','tool-line small',lim));
    }
    wrap.append(card);
   }
  }

  s.draw=draw;
  ui.panel('steady-assist',mode==='check'?'Check take':'Stabilize video',wrap,cleanup);
  draw();
  T.look().then(()=>{if(session===s)draw();}).catch(()=>{});
 }

 function openHere(mode='stabilize'){
  const list=[ui.selected(),...ui.under()].filter(Boolean);
  const c=list.find(x=>isVideoClip(x,ui.media(x)));
  if(!c)throw Error('Select a video clip on the timeline first.');
  ui.select(c.id);
  return open(c.id,mode);
 }

 const shows=(subject,tool)=>!!(session?.wrap.isConnected&&session.assetId===subject&&(tool===TOOLS.stabilize?session.mode==='stabilize':session.mode==='check'));
 const draw=()=>{session?.draw?.();};
 const edited=()=>{session?.draw?.();};
 const reset=()=>{if(session){session.preview?.dispose();session=null;}};
 const keys=()=>false;

 return {install,open,openHere,shows,draw,edited,reset,keys,model};
})();
if(typeof module!=='undefined'&&module.exports)module.exports=steadyAssist;
