'use strict';
// Subject tracking and automatic reframing via media-reframe.
// Nothing on the timeline changes until the person clicks Apply, and every change is a single Undo step.
const reframeAssist=(()=>{
 const M=typeof movieModel!=='undefined'?movieModel:null;
 const TOOLS={track:'track-subject',reframe:'reframe-video'};
 const ASPECTS=[
  ['9:16','Vertical'],
  ['1:1','Square'],
  ['4:5','Portrait'],
  ['16:9','Wide'],
 ];
 const ASPECT_DIMS={
  '9:16':[1080,1920],
  '1:1':[1080,1080],
  '4:5':[1080,1350],
  '16:9':[1920,1080],
 };
 const BACKGROUNDS=[
  ['blur','Blurred sides'],
  ['#000000','Black bars'],
  ['#18181b','Dark gray'],
  ['#ffffff','White bars'],
 ];
 const REVIEW_MARKER_RE=/^(?:Track check|Track lost): /;
 const FOLLOW_LABELS={subject:'Tracked subject','movement and detail':'Motion & detail',nothing:'None'};

 const round2=v=>{const r=Math.round((Number(v)||0)*100)/100;return r===0?0:r;};
 const round4=v=>{const r=Math.round((Number(v)||0)*10000)/10000;return r===0?0:r;};
 const clamp=(n,lo,hi)=>Math.max(lo,Math.min(hi,n));
 const clock=s=>{const n=Math.max(0,Number(s)||0),m=Math.floor(n/60);return m+':'+(n%60).toFixed(1).padStart(4,'0');};
 const mediaPayload=a=>({id:a.id,grant:a.grant||'',size:a.size??null,modified:a.modified||null});
 const isHex=s=>typeof s==='string'&&/^#[0-9a-fA-F]{6}$/.test(s);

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

 function normalizeBox(rect,time=null){
  let x,y,w,h;
  if(Array.isArray(rect)&&rect.length===4){[x,y,w,h]=rect.map(Number);}
  else if(rect&&typeof rect==='object'){
   x=Number(rect.x);y=Number(rect.y);
   w=Number(rect.width??rect.w);h=Number(rect.height??rect.h);
  }else{throw Error('Draw a box around the subject first.');}
  if(![x,y,w,h].every(Number.isFinite))throw Error('Draw a valid box around the subject.');
  x=clamp(x,0,0.995);y=clamp(y,0,0.995);
  w=clamp(w,0.005,1-x);h=clamp(h,0.005,1-y);
  const out={x:round4(x),y:round4(y),width:round4(w),height:round4(h)};
  if(time!=null&&Number.isFinite(Number(time))&&Number(time)>=0)out.time=round2(clamp(Number(time),0,86400));
  return out;
 }

 function buildTrackRequest(clip,asset,opts={},fps=30){
  if(!isVideoClip(clip,asset))throw Error('Select a video clip first.');
  if(!opts.box)throw Error('Draw a box around the subject first.');
  const box=normalizeBox(opts.box,opts.box.time??null);
  const settings={box};
  if(opts.wait!==''&&opts.wait!=null&&Number.isFinite(Number(opts.wait))){
   settings.wait=round2(clamp(Number(opts.wait),0,3600));
  }
  if(Array.isArray(opts.corrections)&&opts.corrections.length){
   settings.corrections=opts.corrections.slice(0,200).map(f=>{
    const t=round2(clamp(Number(f.time),0,86400));
    if(f.hidden)return {time:t,hidden:true};
    return {time:t,...normalizeBox(f,null)};
   });
  }
  if(opts.rangeOnly){
   const r=clipRangeSeconds(clip,asset,fps);
   if(!r)throw Error('This clip range is too short (minimum 0.1 s).');
   settings.start=r.start;settings.end=r.end;
  }
  return {tool:TOOLS.track,media:mediaPayload(asset),settings};
 }

 function buildReframeRequest(clip,asset,opts={},fps=30){
  if(!isVideoClip(clip,asset))throw Error('Select a video clip first.');
  const aspect=ASPECTS.some(a=>a[0]===opts.aspect)?opts.aspect:'9:16';
  const mode=opts.mode==='fit'?'fit':'fill';
  const settings={aspect,mode,render:opts.render!==false};
  if(mode==='fill'&&opts.track_job_id){
   if(typeof opts.track_job_id!=='string'||!/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(opts.track_job_id)){
    throw Error('Choose a valid subject track.');
   }
   settings.track_job_id=opts.track_job_id;
  }
  if(mode==='fit'){
   const bg=opts.background||'blur';
   if(bg!=='blur'&&!isHex(bg))throw Error('Choose blur or a #RRGGBB background color.');
   settings.background=bg;
  }
  if(opts.zoom!==''&&opts.zoom!=null&&Number.isFinite(Number(opts.zoom))){
   settings.zoom=round2(clamp(Number(opts.zoom),1,8));
  }
  if(opts.room!==''&&opts.room!=null&&Number.isFinite(Number(opts.room))){
   settings.room=round2(clamp(Number(opts.room),0,0.45));
  }
  if(opts.max_speed!==''&&opts.max_speed!=null&&Number.isFinite(Number(opts.max_speed))){
   settings.max_speed=round2(clamp(Number(opts.max_speed),0.05,20));
  }
  if(opts.max_acceleration!==''&&opts.max_acceleration!=null&&Number.isFinite(Number(opts.max_acceleration))){
   settings.max_acceleration=round2(clamp(Number(opts.max_acceleration),0.05,200));
  }
  const cTop=opts.clear_top!=null&&opts.clear_top!==''?clamp(Number(opts.clear_top)||0,0,0.8):0;
  const cBot=opts.clear_bottom!=null&&opts.clear_bottom!==''?clamp(Number(opts.clear_bottom)||0,0,0.8):0;
  if(cTop>0||cBot>0){
   if(cTop+cBot>0.85)throw Error('Clear areas leave no room for the picture.');
   settings.clear={top:round2(cTop),bottom:round2(cBot)};
  }
  if(opts.long_side!==''&&opts.long_side!=null&&Number.isFinite(Number(opts.long_side))){
   settings.long_side=Math.round(clamp(Number(opts.long_side),160,7680));
  }
  if(opts.quality!==''&&opts.quality!=null&&Number.isFinite(Number(opts.quality))){
   settings.quality=round2(clamp(Number(opts.quality),0,40));
  }
  if(Array.isArray(opts.keep)&&opts.keep.length){
   settings.keep=opts.keep.slice(0,16).map(k=>{
    const item={};
    if(k.name)item.name=String(k.name).slice(0,64);
    if(k.start!=null)item.start=round2(clamp(Number(k.start),0,86400));
    if(k.end!=null)item.end=round2(clamp(Number(k.end),0,86400));
    if(k.track_job_id)item.track_job_id=k.track_job_id;
    else Object.assign(item,normalizeBox(k,null));
    return item;
   });
  }
  if(Array.isArray(opts.keyframes)&&opts.keyframes.length){
   settings.keyframes=opts.keyframes.slice(0,200).map(k=>({...k}));
  }
  if(opts.rangeOnly){
   const r=clipRangeSeconds(clip,asset,fps);
   if(!r)throw Error('This clip range is too short (minimum 0.1 s).');
   settings.start=r.start;settings.end=r.end;
  }
  return {tool:TOOLS.reframe,media:mediaPayload(asset),settings};
 }

 function stable(v){
  if(Array.isArray(v))return '['+v.map(stable).join(',')+']';
  if(v&&typeof v==='object')return '{'+Object.keys(v).sort().map(k=>JSON.stringify(k)+':'+stable(v[k])).join(',')+'}';
  return JSON.stringify(v);
 }

 const stampMatch=(src,size,mod)=>(size==null||size===src?.size)&&(!mod||String(mod)===String(src?.modified));

 function sameTrackJob(job,asset,settings,matchesFn){
  const match=matchesFn||stampMatch;
  if(!job||job.tool!==TOOLS.track||job.subject!==asset?.id)return false;
  if(!match(job.source,asset?.size,asset?.modified))return false;
  return stable(job.asked||{})===stable(settings||{});
 }

 function sameReframeJob(job,asset,settings,matchesFn){
  const match=matchesFn||stampMatch;
  if(!job||job.tool!==TOOLS.reframe||job.subject!==asset?.id)return false;
  if(!match(job.source,asset?.size,asset?.modified))return false;
  return stable(job.asked||{})===stable(settings||{});
 }

 function applyReframedToMovie(data,clipId,reframedAsset,opts={}){
  if(!M)throw Error('Movie model unavailable.');
  const clip=M.get(data.clips,clipId);
  M.require(clip&&clip.kind==='video','Select a video clip first.');
  M.require(reframedAsset&&reframedAsset.path&&!reframedAsset.offline,'The reframed video file could not be opened.');
  let target=data.assets.find(a=>a.path===reframedAsset.path&&a.size===reframedAsset.size&&String(a.modified)===String(reframedAsset.modified));
  const aspect=opts.aspect||'Reframed';
  if(!target){
   target={...reframedAsset,name:(opts.label||'Video')+' · '+aspect};
   data.assets.push(target);
  }
  if(opts.matchCanvas&&target.width&&target.height){
   M.sceneSize(data,target.width,target.height,data.rate);
  }
  const latest=M.get(data.clips,clipId);
  const fps=M.rate(data.rate),speed=latest.speed??1;
  const nextSrc=opts.rangeOnly?0:(latest.src||0);
  const maxFrames=Math.floor((target.duration-nextSrc)*fps/speed+0.0001);
  const patch={asset:target.id,src:nextSrc};
  if(opts.matchCanvas&&target.width&&target.height){
   patch.x=0;patch.y=0;patch.w=target.width;patch.h=target.height;patch.fit='contain';
  }
  if(maxFrames>=1&&latest.n>maxFrames)patch.n=maxFrames;
  if(latest.audioTrack&&(!target.audio||latest.audioTrack>=target.audio.length))patch.audioTrack=0;
  M.patchClip(data,latest.id,patch);
  M.validate(data);
  return target.id;
 }

 function trackReviewMarkersForClip(clip,trackResult,fps){
  if(!clip||!trackResult||!(fps>0))return [];
  const srcStart=Number(clip.src)||0,speed=clip.speed??1;
  if(!(speed>0)||clip.reverse)return [];
  const cEnd=clip.at+clip.n;
  const seen=new Set(),out=[];
  const add=(sec,label)=>{
   if(!Number.isFinite(Number(sec)))return;
   const frame=Math.round(clip.at+(Number(sec)-srcStart)*fps/speed);
   if(frame<clip.at||frame>=cEnd)return;
   const key=frame+'|'+label;
   if(seen.has(key))return;
   seen.add(key);out.push({at:frame,name:label});
  };
  for(const u of trackResult.unsure||[]){
   add(u.start,u.followed?'Track check: Verify subject':'Track check: Possible subject');
  }
  if(trackResult.last_seen!=null){
   add(trackResult.last_seen,'Track lost: Last seen');
  }
  return out.sort((a,b)=>a.at-b.at);
 }

 function applyTrackMarkersToMovie(data,clipId,trackResult,opts={}){
  if(!M)throw Error('Movie model unavailable.');
  const fps=M.rate(data.rate),clip=M.get(data.clips,clipId);
  M.require(clip,'Select a video clip first.');
  const next=trackReviewMarkersForClip(clip,trackResult,fps);
  const cEnd=M.end(clip);
  let removedCount=0;
  let kept=(data.markers||[]).slice();
  if(opts.replaceExisting!==false){
   kept=kept.filter(m=>{
    const hit=m.at>=clip.at&&m.at<cEnd&&REVIEW_MARKER_RE.test(m.name||'');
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
  TOOLS,ASPECTS,ASPECT_DIMS,BACKGROUNDS,REVIEW_MARKER_RE,FOLLOW_LABELS,
  isVideoClip,clipRangeSeconds,normalizeBox,buildTrackRequest,buildReframeRequest,
  sameTrackJob,sameReframeJob,applyReframedToMovie,
  trackReviewMarkersForClip,applyTrackMarkersToMovie,
 };

 // --- Live UI panel -----------------------------------------------------------
 let T=null,ui=null,session=null;
 const task=(b,key)=>{b.dataset.task=key;return b;};
 const openJob=j=>['queued','running'].includes(j?.status);

 const savedReframe={
  aspect:'9:16',mode:'fill',background:'blur',follow:'auto',trackJobId:null,
  zoom:1,room:0.1,max_speed:1.5,clear_top:0,clear_bottom:0,
  long_side:'',quality:'',rangeOnly:false,keepArea:null,keepAssetId:null,
  matchCanvas:false,
 };
 const savedTrack={
  box:null,boxAssetId:null,wait:4,rangeOnly:false,
  corrections:[],corrAssetId:null,
 };

 function install(tools,api){T=tools;ui=api;}

 function metric(label,value){
  const cell=ui.el('div','reframe-metric');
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

 function makeVideoPreview(origPath,jobId){
  let active='reframed',disposed=false,vid=null,srcRef='',srcOrig=ui.source(origPath),cur=0;
  let origBtn=null,refBtn=null;
  function dispose(){
   disposed=true;
   if(vid){vid.onloadedmetadata=null;vid.pause();vid.removeAttribute('src');vid.load();vid=null;}
  }
  async function loadRef(){
   if(srcRef)return srcRef;
   const res=await T.ask('look',{id:jobId,index:0},T.who());
   if(disposed)return '';
   srcRef=ui.source(res.path);
   return srcRef;
  }
  async function switchTo(which){
   if(disposed||which===active)return;
   if(vid)cur=vid.currentTime||0;
   active=which;
   ui.attr(origBtn,'aria-pressed',active==='orig');
   ui.attr(refBtn,'aria-pressed',active==='reframed');
   const next=which==='reframed'?await loadRef():srcOrig;
   if(disposed||!next||!vid)return;
   const keep=cur;
   vid.onloadedmetadata=()=>{if(!disposed&&vid){vid.currentTime=Math.min(keep,Math.max(0,(vid.duration||keep)-0.05));}};
   vid.src=next;
  }
  function mount(){
   const box=ui.el('div','reframe-preview');
   const seg=ui.el('div','movie-segments reframe-preview-bar');
   origBtn=task(ui.btn('Original',null,()=>switchTo('orig'),'Original'),'preview-orig');
   refBtn=task(ui.btn('Reframed',null,()=>switchTo('reframed'),'Reframed'),'preview-reframed');
   ui.attr(origBtn,'aria-pressed',false);ui.attr(refBtn,'aria-pressed',true);
   seg.append(origBtn,refBtn);
   vid=ui.el('video','reframe-video');
   vid.muted=true;vid.controls=true;vid.playsInline=true;vid.preload='metadata';
   ui.attr(vid,'aria-label','Reframing preview');
   box.append(seg,vid);
   loadRef().then(url=>{if(!disposed&&vid&&active==='reframed'&&url)vid.src=url;}).catch(()=>{});
   return box;
  }
  return {mount,dispose};
 }

 function sourceTimeAtNow(clip){
  if(!clip)return 0;
  const local=clamp((ui.now()??clip.at)-clip.at,0,Math.max(0,clip.n-1));
  return round2((clip.src||0)+local*(clip.speed??1)/Math.max(1,ui.fps()));
 }

 function cancelPick(s=session){
  if(!s)return;
  s.picking=false;
  ui.cancelPick?.();
 }

 function open(id=null,initialMode='reframe'){
  if(!ui||!T)return;
  T.keep([],T.who());
  const mode=initialMode==='track'?'track':'reframe';
  let clipId=id;
  if(!clipId){
   const pick=[ui.selected(),...ui.under()].filter(Boolean).find(c=>isVideoClip(c,ui.media(c)));
   clipId=pick?.id||null;
  }
  const c=clipId?ui.clip(clipId):null,a=c&&ui.media(c);
  if(!isVideoClip(c,a))throw Error('Select a video clip on the timeline first.');

  const wrap=ui.body();wrap.classList.add('tool-sheet','reframe-sheet');
  const s={
   wrap,mode,clipId:c.id,assetId:a.id,movie:ui.movie(),mark:T.stamp(a),
   picking:false,drawn:'',undoAt:null,undoOrigin:null,trackUndoAt:null,preview:null,
   line:null,meter:null,time:null,goFront:null,
  };
  const stopPreview=()=>{if(s.preview){s.preview.dispose();s.preview=null;}};
  const cleanup=()=>{if(session===s)session=null;cancelPick(s);stopPreview();};
  session=s;

  function findDoneTracks(asset){
   return asset?T.of(TOOLS.track,asset.id).filter(j=>j.status==='done'&&T.matches(j.source,asset.size,asset.modified)):[];
  }
  function findLastTrack(asset){return asset?T.of(TOOLS.track,asset.id).at(-1)||null:null;}
  function findDoneReframes(asset){
   return asset?T.of(TOOLS.reframe,asset.id).filter(j=>j.status==='done'&&T.matches(j.source,asset.size,asset.modified)):[];
  }
  function findLastReframe(asset){return asset?T.of(TOOLS.reframe,asset.id).at(-1)||null:null;}

  function activeTrackId(asset){
   const tracks=findDoneTracks(asset);
   if(!tracks.length||savedReframe.follow==='motion')return null;
   if(savedReframe.trackJobId&&tracks.some(j=>j.id===savedReframe.trackJobId))return savedReframe.trackJobId;
   return tracks.at(-1).id;
  }

  function currentTrackReq(){
   const clip=s.clipId&&ui.clip(s.clipId),asset=clip&&ui.media(clip);
   if(!isVideoClip(clip,asset))return {error:'Select a video clip on the timeline.'};
   const box=savedTrack.boxAssetId===asset.id?savedTrack.box:null;
   const corrections=savedTrack.corrAssetId===asset.id?savedTrack.corrections:[];
   return {req:buildTrackRequest(clip,asset,{box,wait:savedTrack.wait,corrections,rangeOnly:savedTrack.rangeOnly},ui.fps()),clip,asset};
  }

  function currentReframeReq(render=true){
   const clip=s.clipId&&ui.clip(s.clipId),asset=clip&&ui.media(clip);
   if(!isVideoClip(clip,asset))return {error:'Select a video clip on the timeline.'};
   const keep=[];
   if(savedReframe.keepAssetId===asset.id&&savedReframe.keepArea){
    keep.push({name:'Keep area',...savedReframe.keepArea});
   }
   const track_job_id=savedReframe.mode==='fill'?activeTrackId(asset):null;
   return {
    req:buildReframeRequest(clip,asset,{
     aspect:savedReframe.aspect,
     mode:savedReframe.mode,
     background:savedReframe.background,
     track_job_id,
     zoom:savedReframe.zoom!==1?savedReframe.zoom:'',
     room:savedReframe.room!==0.1?savedReframe.room:'',
     max_speed:savedReframe.max_speed!==1.5?savedReframe.max_speed:'',
     clear_top:savedReframe.clear_top,
     clear_bottom:savedReframe.clear_bottom,
     long_side:savedReframe.long_side,
     quality:savedReframe.quality,
     keep,
     rangeOnly:savedReframe.rangeOnly,
     render,
    },ui.fps()),
    clip,asset,
   };
  }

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

  function drawUnsure(list,taskPrefix){
   if(!list?.length)return null;
   const box=ui.el('div','reframe-findings');
   list.forEach((u,i)=>{
    const who=u.of&&u.of!=='subject'?u.of+': ':'';
    const lbl=who+(u.followed?'Check subject':'Possible subject')+' · '+clock(u.start)+'–'+clock(u.end);
    const b=task(ui.btn(lbl,null,()=>{
     const clip=ui.clip(s.clipId);if(!clip)return;
     const frame=Math.round(clip.at+(Number(u.start)-(clip.src||0))*ui.fps()/(clip.speed??1));
     ui.showAt(clamp(frame,clip.at,Math.max(clip.at,M.end(clip)-1)),true);
    },lbl,'reframe-finding'+(u.followed?'':' unsure')),taskPrefix+'-'+i);
    if(u.reason)b.title=u.reason;
    box.append(b);
   });
   return box;
  }

  const draw=()=>{
   if(!wrap.isConnected){cleanup();return;}
   if(ui.movie()!==s.movie){cleanup();ui.close();return;}

   if(s.mode==='reframe'&&s.undoOrigin&&s.undoAt!==ui.revision()){
    const cur=s.clipId&&ui.clip(s.clipId);
    if(!cur||ui.media(cur)?.id===s.undoOrigin.assetId){
     s.clipId=s.undoOrigin.clipId;s.assetId=s.undoOrigin.assetId;s.mark=s.undoOrigin.mark;
     s.undoOrigin=null;
    }
   }

   const activeTool=s.mode==='track'?TOOLS.track:TOOLS.reframe;
   const working=T.busy(activeTool,s.assetId);
   const activeJob=T.latest(activeTool,s.assetId);
   const away=!!(activeJob&&activeJob.elsewhere&&openJob(activeJob));
   const startErr=T.problem(activeTool,s.assetId);
   const asset=ui.asset(s.assetId);
   const tracks=findDoneTracks(asset);
   const doneTrack=tracks.at(-1)||null;
   const lastTrack=findLastTrack(asset);
   const reframes=findDoneReframes(asset);
   const doneReframe=reframes.at(-1)||null;
   const lastReframe=findLastReframe(asset);

   let payload=null;
   try{payload=s.mode==='track'?currentTrackReq():currentReframeReq(true);}
   catch(e){payload={error:String(e.message||e)};}

   const sig=[
    s.mode,s.clipId||'',s.assetId||'',s.picking,s.undoAt===ui.revision(),s.trackUndoAt===ui.revision(),
    working,away,startErr,doneTrack?.id||'',lastTrack?.id||'',lastTrack?.status||'',
    doneReframe?.id||'',lastReframe?.id||'',lastReframe?.status||'',
    tracks.length,
    s.mode==='track'?JSON.stringify(savedTrack):JSON.stringify(savedReframe),
    payload?.error||'',
   ].join('|');

   if(s.drawn!==sig){
    const held=wrap.contains(document.activeElement)?document.activeElement:null;
    const key=held?.dataset.task,first=!s.drawn;
    s.drawn=sig;s.line=null;s.meter=null;s.time=null;s.goFront=null;
    stopPreview();
    wrap.replaceChildren();
    const titleEl=document.querySelector('#utility[data-panel=movie-reframe-assist] #panelHeader h2');
    if(titleEl)titleEl.textContent=s.mode==='track'?'Track subject':'Auto reframe';

    const modes=ui.el('div','movie-segments reframe-modes');
    for(const [m,lbl] of [['reframe','Auto reframe'],['track','Track subject']]){
     const b=task(ui.btn(lbl,null,()=>{
      if(s.mode===m)return;
      cancelPick(s);stopPreview();s.mode=m;draw();
     },lbl),'mode-'+m);
     ui.attr(b,'aria-pressed',s.mode===m);
     modes.append(b);
    }
    wrap.append(modes);

    if(s.mode==='reframe')drawReframe(payload,asset,tracks,doneReframe,lastReframe,working,away,startErr);
    else drawTrack(payload,asset,doneTrack,lastTrack,working,away,startErr);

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

  function drawReframe(payload,asset,tracks,done,last,working,away,startErr){
   const form=ui.el('div','reframe-form');
   const aspectBar=ui.el('div','movie-segments reframe-aspects');
   for(const [ratio,name] of ASPECTS){
    const b=task(ui.btn(ratio+' '+name,null,()=>{savedReframe.aspect=ratio;draw();},ratio),'aspect-'+ratio);
    b.title=name+' ('+ratio+')';
    ui.attr(b,'aria-pressed',savedReframe.aspect===ratio);
    aspectBar.append(b);
   }
   form.append(aspectBar);

   form.append(ui.field('Framing',task(ui.choice('Framing',[
    ['fill','Fill · Moving crop'],
    ['fit','Fit · Whole picture'],
   ],savedReframe.mode,v=>{savedReframe.mode=v;draw();}),'reframe-mode')));

   if(savedReframe.mode==='fit'){
    form.append(ui.field('Background',task(ui.choice('Background',BACKGROUNDS,savedReframe.background,v=>{
     savedReframe.background=v;draw();
    }),'reframe-bg')));
   }else{
    if(tracks.length){
     const curTrack=activeTrackId(asset);
     const opts=[];
     const tFound=j=>{
      const tot=Math.max(1,Number(j.result?.frames)||0);
      return Math.round(((Number(j.result?.found)||0)/tot)*100)+'%';
     };
     opts.push(['track','Subject · '+tFound(tracks.find(j=>j.id===curTrack)||tracks.at(-1))]);
     opts.push(['motion','Motion & detail']);
     form.append(ui.field('Follow',task(ui.choice('Follow',opts,curTrack?'track':'motion',v=>{
      savedReframe.follow=v;
      if(v==='track'&&!savedReframe.trackJobId)savedReframe.trackJobId=tracks.at(-1).id;
      draw();
     }),'reframe-follow')));
    }else{
     const hintRow=ui.row(task(ui.btn('Track a subject','guide',()=>{
      cancelPick(s);s.mode='track';draw();
     },'Track a subject'),'go-track'));
     form.append(hintRow);
    }
   }

   const more=ui.el('details','tool-more');more.append(ui.el('summary','','Options'));
   const addRange=(lbl,key,min,max,step,fmtFn,val,onChange)=>{
    const r=ui.el('label','movie-slider'),inp=task(ui.el('input'),key),out=ui.el('output');
    inp.type='range';inp.min=String(min);inp.max=String(max);inp.step=String(step);inp.value=String(val);
    ui.attr(inp,'aria-label',lbl);
    const show=()=>{out.textContent=fmtFn(Number(inp.value));ui.attr(inp,'aria-valuetext',out.textContent);};
    inp.oninput=show;
    inp.onchange=()=>{onChange(Number(inp.value));draw();};
    show();r.append(ui.el('span','',lbl),inp,out);
    return r;
   };
   more.append(addRange('Zoom','reframe-zoom',1,3,0.05,v=>v.toFixed(2)+'×',savedReframe.zoom,v=>{savedReframe.zoom=v;}));
   more.append(addRange('Clear bottom','reframe-clear-bottom',0,40,5,v=>v+'%',Math.round(savedReframe.clear_bottom*100),v=>{savedReframe.clear_bottom=v/100;}));
   more.append(addRange('Clear top','reframe-clear-top',0,40,5,v=>v+'%',Math.round(savedReframe.clear_top*100),v=>{savedReframe.clear_top=v/100;}));
   more.append(addRange('Deadzone','reframe-room',0,35,5,v=>v+'%',Math.round(savedReframe.room*100),v=>{savedReframe.room=v/100;}));
   more.append(addRange('Pan speed','reframe-speed',0.2,4,0.1,v=>v.toFixed(1),savedReframe.max_speed,v=>{savedReframe.max_speed=v;}));

   more.append(ui.field('Size',task(ui.choice('Output size',[
    ['','Auto'],
    ['720','720 px'],
    ['1080','1080 px'],
    ['1920','1920 px'],
   ],savedReframe.long_side,v=>{savedReframe.long_side=v;draw();}),'reframe-size')));

   more.append(ui.field('Quality',task(ui.choice('Quality',[
    ['','Balanced (18)'],
    ['14','High (14)'],
    ['24','Fast (24)'],
   ],savedReframe.quality,v=>{savedReframe.quality=v;draw();}),'reframe-quality')));

   const keepRow=ui.row();
   const hasKeep=savedReframe.keepAssetId===asset?.id&&!!savedReframe.keepArea;
   const keepBtn=task(ui.btn(s.picking==='keep'?'Cancel pick':hasKeep?'Repick keep area':'Pick keep area','guide',()=>{
    if(s.picking){cancelPick(s);draw();return;}
    s.picking='keep';draw();
    ui.pickArea?.(s.clipId,rect=>{
     s.picking=false;savedReframe.keepArea=normalizeBox(rect,null);savedReframe.keepAssetId=s.assetId;draw();
    },()=>{s.picking=false;draw();},'Drag an area to keep in frame · Esc to cancel');
   },'Pick keep area'),'pick-keep');
   keepRow.append(keepBtn);
   if(hasKeep){
    keepRow.append(task(ui.btn('Clear','close',()=>{savedReframe.keepArea=null;savedReframe.keepAssetId=null;draw();},'Clear'),'clear-keep'));
   }
   more.append(keepRow);

   const rLbl=ui.el('label','tool-place'),rCb=task(ui.el('input'),'reframe-range');rCb.type='checkbox';rCb.checked=savedReframe.rangeOnly;
   rCb.onchange=()=>{savedReframe.rangeOnly=rCb.checked;draw();};
   rLbl.append(rCb,ui.el('span','','Clip range only'));more.append(rLbl);
   if(s.picking==='keep'||hasKeep)more.open=true;
   form.append(more);
   wrap.append(form);

   const runReframe=render=>{
    cancelPick(s);
    const p=currentReframeReq(render);
    if(p.error)throw Error(p.error);
    return T.start(TOOLS.reframe,p.asset.id,p.req);
   };
   if(working){
    drawBusy(TOOLS.reframe,s.assetId,'Auto reframe',away);
   }else{
    const goLabel=done?'Reframe again':'Reframe clip';
    const goBtn=task(ui.btn(goLabel,'video',()=>runReframe(true),goLabel,done?'':'commit'),'analyze-reframe');
    const planBtn=task(ui.btn('Plan path only','controls',()=>runReframe(false),'Plan path only'),'plan-reframe');
    goBtn.disabled=planBtn.disabled=!!payload.error;
    const row=ui.row(goBtn,planBtn);
    if(s.undoAt===ui.revision())row.append(task(ui.btn('Undo','back',()=>{ui.undo();draw();},'Undo'),'undo-reframe'));
    wrap.append(row);
   }

   if(!working&&(startErr||last&&last!==done&&last.status!=='done')){
    const text=startErr||(last.status==='cancelled'?'Cancelled. Nothing was changed.':last.error||'This did not finish.');
    const p=ui.el('p','tool-line strong',text);ui.attr(p,'role','status');wrap.append(p);
   }

   if(done&&!working){
    const r=done.result,card=ui.el('div','reframe-card');
    const hasFile=(r.files?.length||0)>0;
    const warn=!!(r.damaged||(r.unsure?.length));
    const head=ui.el('div','reframe-card-head');
    head.append(ui.el('span','reframe-badge'+(warn?' warn':''),(hasFile?'Reframed':'Path planned')+' · '+r.aspect));
    if(r.width&&r.height)head.append(ui.el('span','reframe-meta',r.width+'×'+r.height+(r.fps?' · '+Math.round(r.fps)+' fps':'')));
    card.append(head);

    const metrics=ui.el('div','reframe-metrics');
    metrics.append(metric('Followed',FOLLOW_LABELS[r.followed]||r.followed||'None'));
    if(r.subject_visible?.percent!=null)metrics.append(metric('Subject in frame',Math.round(r.subject_visible.percent)+'%'));
    if(r.motion?.still_percent!=null)metrics.append(metric('Still camera',Math.round(r.motion.still_percent)+'%'));
    if(r.shots?.length)metrics.append(metric('Shots',String(r.shots.length)));
    if(r.clear_area_covered_percent!=null&&r.clear_area_covered_percent>0){
     metrics.append(metric('Clear covered',Math.round(r.clear_area_covered_percent)+'%'));
    }
    card.append(metrics);

    if(hasFile&&asset?.path){
     s.preview=makeVideoPreview(asset.path,done.id);
     card.append(s.preview.mount());
    }

    const unsureEl=drawUnsure(r.unsure,'reframe-finding');
    if(unsureEl)card.append(unsureEl);

    if(r.advice?.length){
     const ul=ui.el('ul','tool-list');
     for(const n of r.advice)ul.append(ui.el('li','',n));
     card.append(ul);
    }

    if(r.note)card.append(ui.el('p','tool-line small',r.note));

    if(hasFile){
     const actions=ui.el('div','color-actions');
     const mLbl=ui.el('label','tool-place'),mCb=task(ui.el('input'),'reframe-match-canvas');
     mCb.type='checkbox';mCb.checked=savedReframe.matchCanvas;
     mCb.onchange=()=>{savedReframe.matchCanvas=mCb.checked;draw();};
     mLbl.append(mCb,ui.el('span','','Resize canvas to '+r.aspect));
     actions.append(mLbl);

     const aRow=ui.row(task(ui.btn('Apply to clip','check',async()=>{
      if(ui.movie()!==s.movie)throw Error('This movie changed. Open Auto reframe again.');
      const cur=ui.clip(s.clipId),curAsset=cur&&ui.media(cur);
      if(!cur||!curAsset||T.stamp(curAsset)!==s.mark)throw Error('This clip changed. Reframe it again.');
      const res=await T.ask('look',{id:done.id,index:0},T.who());
      const refAsset=await ui.importFile(res.path);
      stopPreview();
      s.undoOrigin={clipId:s.clipId,assetId:s.assetId,mark:s.mark};
      const rangeOnly=done.asked?.start!=null||done.asked?.end!=null;
      let nextAssetId=s.assetId;
      ui.edit('Auto reframe clip',d=>{
       nextAssetId=applyReframedToMovie(d,s.clipId,refAsset,{
        rangeOnly,aspect:r.aspect,matchCanvas:savedReframe.matchCanvas,label:cur.name||curAsset.name||'Video',
       });
      });
      s.undoAt=ui.revision();s.assetId=nextAssetId;
      const nc=ui.clip(s.clipId),na=nc&&ui.media(nc);
      if(na)s.mark=T.stamp(na);
      toast('Applied '+r.aspect+' reframe · Ctrl+Z to undo');
      draw();
     },'Apply to clip','commit'),'apply-reframe'));
     aRow.append(task(ui.btn('Save copy','export',async()=>{
      if((await T.ask('save',{id:done.id,index:0},T.who())).saved)toast('Saved reframed video');
     },'Save copy'),'save-reframe'));
     actions.append(aRow);
     actions.append(twoStepRemove('remove-reframe',done,()=>draw()));
     card.append(actions);
    }
    wrap.append(card);
   }
  }

  function drawTrack(payload,asset,done,last,working,away,startErr){
   const form=ui.el('div','reframe-form');
   const hasBox=savedTrack.boxAssetId===asset?.id&&!!savedTrack.box;
   const pickLabel=s.picking==='subject'?'Cancel box':hasBox?'Redraw subject box':'Draw subject box';
   const pickBtn=task(ui.btn(pickLabel,'guide',()=>{
    if(s.picking){cancelPick(s);draw();return;}
    s.picking='subject';draw();
    ui.pickArea?.(s.clipId,rect=>{
     const clip=ui.clip(s.clipId);
     const time=sourceTimeAtNow(clip);
     s.picking=false;savedTrack.box=normalizeBox(rect,time);savedTrack.boxAssetId=s.assetId;draw();
    },()=>{s.picking=false;draw();},'Drag a box around the subject · Esc to cancel');
   },pickLabel,hasBox?'':'commit'),'pick-subject');
   const pRow=ui.row(pickBtn);
   if(hasBox)pRow.append(task(ui.btn('Clear','close',()=>{savedTrack.box=null;savedTrack.boxAssetId=null;draw();},'Clear'),'clear-subject'));
   form.append(pRow);

   if(s.picking==='subject'){
    form.append(ui.el('p','tool-line small','Drag a box around the subject on the monitor. Press Esc to cancel.'));
   }else if(hasBox){
    const b=savedTrack.box;
    form.append(ui.el('p','tool-line small','Box at '+clock(b.time||0)+' · '+Math.round(b.width*100)+'% × '+Math.round(b.height*100)+'%'));
   }else{
    form.append(ui.el('p','tool-line small','Move the playhead to a clear frame, then draw a box around the subject.'));
   }

   const more=ui.el('details','tool-more');more.append(ui.el('summary','','Options'));
   const waitIn=ui.el('input');waitIn.type='number';waitIn.min='0';waitIn.max='60';waitIn.step='0.5';waitIn.value=String(savedTrack.wait);
   waitIn.onchange=()=>{savedTrack.wait=clamp(Number(waitIn.value)||0,0,60);draw();};
   more.append(ui.field('Wait after lost (s)',waitIn));
   const rLbl=ui.el('label','tool-place'),rCb=task(ui.el('input'),'track-range');rCb.type='checkbox';rCb.checked=savedTrack.rangeOnly;
   rCb.onchange=()=>{savedTrack.rangeOnly=rCb.checked;draw();};
   rLbl.append(rCb,ui.el('span','','Clip range only'));more.append(rLbl);
   form.append(more);
   wrap.append(form);

   const runTrack=()=>{
    cancelPick(s);
    const p=currentTrackReq();
    if(p.error)throw Error(p.error);
    return T.start(TOOLS.track,p.asset.id,p.req);
   };
   if(working){
    drawBusy(TOOLS.track,s.assetId,'Track subject',away);
   }else{
    const goLabel=done?'Track again':'Track subject';
    const goBtn=task(ui.btn(goLabel,'guide',runTrack,goLabel,hasBox&&!done?'commit':''),'analyze-track');
    goBtn.disabled=!hasBox;
    const row=ui.row(goBtn);
    if(s.trackUndoAt===ui.revision())row.append(task(ui.btn('Undo','back',()=>{ui.undo();draw();},'Undo'),'undo-track'));
    wrap.append(row);
   }

   if(!working&&(startErr||last&&last!==done&&last.status!=='done')){
    const text=startErr||(last.status==='cancelled'?'Cancelled. Nothing was changed.':last.error||'This did not finish.');
    const p=ui.el('p','tool-line strong',text);ui.attr(p,'role','status');wrap.append(p);
   }

   if(done&&!working){
    const r=done.result,card=ui.el('div','reframe-card');
    const total=Math.max(1,Number(r.frames)||0);
    const foundPct=Math.round(((Number(r.found)||0)/total)*100);
    const needsReview=!!(r.damaged||r.lost>0||(r.unsure?.length));
    const head=ui.el('div','reframe-card-head');
    head.append(ui.el('span','reframe-badge'+(needsReview?' warn':''),needsReview?'Needs review':'Tracked · '+foundPct+'%'));
    head.append(ui.el('span','reframe-meta',r.frames+' frames · '+clock(r.duration||0)));
    card.append(head);

    const corrs=savedTrack.corrAssetId===asset?.id?savedTrack.corrections:[];
    const metrics=ui.el('div','reframe-metrics');
    metrics.append(metric('Found',foundPct+'% ('+(r.found||0)+')'));
    metrics.append(metric('Guessed',String(r.guessed||0)));
    metrics.append(metric('Lost',String(r.lost||0)));
    metrics.append(metric('Cuts',String(r.cuts?.length||0)));
    if(corrs.length)metrics.append(metric('Corrections',String(corrs.length)));
    card.append(metrics);

    const unsureEl=drawUnsure(r.unsure,'track-finding');
    if(unsureEl)card.append(unsureEl);

    const corrRow=ui.row(
     task(ui.btn('Correct box here','guide',()=>{
      if(s.picking){cancelPick(s);draw();return;}
      s.picking='corr';draw();
      ui.pickArea?.(s.clipId,rect=>{
       const clip=ui.clip(s.clipId),t=sourceTimeAtNow(clip);
       s.picking=false;
       if(savedTrack.corrAssetId!==s.assetId){savedTrack.corrections=[];savedTrack.corrAssetId=s.assetId;}
       savedTrack.corrections=savedTrack.corrections.filter(x=>Math.abs(x.time-t)>0.02);
       savedTrack.corrections.push({time:t,...normalizeBox(rect,null)});
       savedTrack.corrections.sort((a,b)=>a.time-b.time);
       draw();
      },()=>{s.picking=false;draw();},'Drag a corrected box at this frame · Esc to cancel');
     },'Correct box here'),'correct-here'),
     task(ui.btn('Mark hidden here','hide',()=>{
      const clip=ui.clip(s.clipId),t=sourceTimeAtNow(clip);
      if(savedTrack.corrAssetId!==s.assetId){savedTrack.corrections=[];savedTrack.corrAssetId=s.assetId;}
      savedTrack.corrections=savedTrack.corrections.filter(x=>Math.abs(x.time-t)>0.02);
      savedTrack.corrections.push({time:t,hidden:true});
      savedTrack.corrections.sort((a,b)=>a.time-b.time);
      draw();
     },'Mark hidden here'),'mark-hidden'),
    );
    card.append(corrRow);

    if(corrs.length){
     const chips=ui.el('div','reframe-chips');
     corrs.forEach((f,i)=>{
      const lbl=(f.hidden?'Hidden':'Box')+' @ '+clock(f.time)+' ×';
      const b=task(ui.btn('Remove correction at '+clock(f.time),null,()=>{
       savedTrack.corrections=savedTrack.corrections.filter((_,idx)=>idx!==i);
       draw();
      },lbl,'reframe-chip'),'remove-corr-'+i);
      chips.append(b);
     });
     card.append(chips);
    }

    const actions=ui.el('div','color-actions');
    actions.append(ui.row(task(ui.btn('Reframe this subject','video',()=>{
     savedReframe.mode='fill';savedReframe.follow='track';savedReframe.trackJobId=done.id;
     cancelPick(s);stopPreview();s.mode='reframe';draw();
    },'Reframe this subject','commit'),'use-track-reframe')));
    if((r.unsure?.length)||r.last_seen!=null){
     actions.append(ui.row(task(ui.btn('Add review markers','mark',()=>{
      let outcome=null;
      ui.edit('Add tracking review markers',d=>{outcome=applyTrackMarkersToMovie(d,s.clipId,r,{replaceExisting:true});});
      s.trackUndoAt=ui.revision();
      toast('Added '+outcome.addedCount+' review marker'+(outcome.addedCount===1?'':'s')+' · Ctrl+Z to undo');
      draw();
     },'Add review markers'),'apply-track-markers')));
    }
    card.append(actions);

    if(r.note)card.append(ui.el('p','tool-line small',r.note));
    wrap.append(card);
   }
  }

  s.draw=draw;
  ui.panel('reframe-assist',mode==='track'?'Track subject':'Auto reframe',wrap,cleanup);
  draw();
  T.look().then(()=>{if(session===s)draw();}).catch(()=>{});
 }

 function openHere(mode='reframe'){
  const list=[ui.selected(),...ui.under()].filter(Boolean);
  const c=list.find(x=>isVideoClip(x,ui.media(x)));
  if(!c)throw Error('Select a video clip on the timeline first.');
  ui.select(c.id);
  return open(c.id,mode);
 }

 const shows=(subject,tool)=>!!(session?.wrap.isConnected&&session.assetId===subject&&(tool===TOOLS.track?session.mode==='track':session.mode==='reframe'));
 const draw=()=>{session?.draw?.();};
 const edited=()=>{session?.draw?.();};
 const reset=()=>{if(session){cancelPick(session);session.preview?.dispose();session=null;}};
 const keys=e=>{
  if(!session?.picking||e.key!=='Escape')return false;
  cancelPick(session);session.draw?.();return true;
 };

 return {install,open,openHere,shows,draw,edited,reset,keys,model};
})();
if(typeof module!=='undefined'&&module.exports)module.exports=reframeAssist;
