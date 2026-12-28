'use strict';
// Real-time video scopes controller (Waveform, RGB Parade, Vectorscope, Histogram).
// Lazy-loads studio-ui/scopes/scopes.js on first open, keeps a single WebGL2/CPU
// engine across rooms, and never modifies clips or live capture.
const scopesDesk=(()=>{
 const DEFAULTS={mode:['waveform','vectorscope'],range:'full',brightness:1,width:380};
 const VALID_SCOPES=['waveform','parade','vectorscope','histogram'];
 const DEFAULT_GRADE={exposure:0,contrast:0,saturation:0,temperature:0,tint:0,look:'neutral'};
 const CLOSE_PATH='M6 6l12 12M18 6L6 18';

 function normalizePrefs(raw){
  const src=raw&&typeof raw==='object'?raw:{};
  let mode=[...DEFAULTS.mode];
  if(src.mode==='all')mode='all';
  else if(Array.isArray(src.mode)&&[1,2,4].includes(src.mode.length)&&new Set(src.mode).size===src.mode.length&&src.mode.every(s=>VALID_SCOPES.includes(s))){
   mode=[...src.mode];
  }
  const range=src.range==='limited'?'limited':'full';
  const rawBright=Number(src.brightness);
  const brightness=Number.isFinite(rawBright)?Math.round(Math.max(.5,Math.min(2,rawBright))*10)/10:DEFAULTS.brightness;
  const rawWidth=Number(src.width);
  const width=Number.isFinite(rawWidth)?Math.round(Math.max(280,Math.min(620,rawWidth))):DEFAULTS.width;
  return {mode,range,brightness,width};
 }

 function gradeMatrix(grade,matrixFn){
  if(!grade||typeof grade!=='object'||typeof matrixFn!=='function')return null;
  const v={...DEFAULT_GRADE,...grade};
  v.look=['neutral','warm','cool'].includes(v.look)?v.look:'neutral';
  const neutral=v.look==='neutral'&&['exposure','contrast','saturation','temperature','tint'].every(k=>!Number(v[k]));
  return neutral?null:matrixFn(v);
 }

 function pickMovieSource({preview,activeFrame,selectedId,visibleClips,poolMap,gradePreview,background,matrixFn,labelOf}){
  const name=typeof labelOf==='function'?labelOf:c=>c?.text||c?.name||'Clip';
  if(preview?.player){
   return {element:preview.player,grade:null,live:false,label:preview.still?'Output frame':'Preview'};
  }
  const clips=Array.isArray(visibleClips)?visibleClips:[];
  const getPool=id=>poolMap instanceof Map?poolMap.get(id):poolMap?.[id];
  const mediaClips=clips.filter(c=>{
   if(!c||!['video','image'].includes(c.kind))return false;
   const item=getPool(c.id);
   return !!(item&&!item.offline&&item.content);
  });
  const chosen=(selectedId&&mediaClips.find(c=>c.id===selectedId))||mediaClips.at(-1)||null;
  if(chosen){
   const item=getPool(chosen.id);
   const previewing=!!(gradePreview&&gradePreview.clip===chosen.id);
   const activeGrade=previewing?gradePreview.grade:chosen.grade;
   return {
    element:item.content,
    grade:gradeMatrix(activeGrade,matrixFn),
    live:false,
    label:name(chosen)+(previewing?' · Preview':''),
   };
  }
  const solidClip=clips.findLast(c=>c&&c.kind==='solid');
  if(solidClip){
   return {
    solid:solidClip.color||'#000000',
    background:background||'#000000',
    opacity:solidClip.opacity??1,
    grade:null,
    live:false,
    label:name(solidClip),
   };
  }
  return {element:null,grade:null,live:false,label:''};
 }

 function hostKind(room,movieActive,animating,cinema){
  if(cinema||animating||['audio','deliver','plugins'].includes(room))return 'none';
  if(room==='edit'&&movieActive)return 'movie';
  if(room==='color')return 'color';
  if(['inputs','live','design','edit'].includes(room))return 'panel';
  return 'none';
 }

 function colorRoomGrade(obsLive,matrix){
  return obsLive?null:(matrix||null);
 }

 const model={DEFAULTS,VALID_SCOPES,normalizePrefs,gradeMatrix,pickMovieSource,hostKind,colorRoomGrade};

 // --- Live DOM controller ----------------------------------------------------
 let modPromise=null,inst=null,loading=false;
 let wantOpen=false,migrating=false,currentHost=null,currentEl=null,currentLive=false,currentGradeKey='';
 let solidCanvas=null,lastSolidKey='';
 let widthPx=DEFAULTS.width,heightPx=320;
 let movieRefs=null,colorRefs=null,panelRefs=null,installed=false;

 const prefs=()=>normalizePrefs(typeof state!=='undefined'?state.settings?.scopes:null);
 const loadScopes=()=>(modPromise||=import('./scopes/scopes.js'));
 const activeMovie=()=>typeof editorDesk!=='undefined'&&!!editorDesk.active?.();
 const isAnimating=()=>typeof animationDesk!=='undefined'&&!!animationDesk.active?.();
 const isCinema=()=>typeof state!=='undefined'&&state.settings?.appearance?.cinema===true;
 const currentKind=()=>typeof state==='undefined'?'none':hostKind(state.room,activeMovie(),isAnimating(),isCinema());

 function savePrefs(patch){
  if(typeof state==='undefined'||!state.settings)return;
  state.settings.scopes=normalizePrefs({...prefs(),...patch});
  if(typeof saveSettings==='function')saveSettings();
 }

 function paintButtons(){
  for(const id of ['movieScopesToggle','colorScopesToggle']){
   const b=$(id);
   if(b)b.setAttribute('aria-pressed',String(wantOpen));
  }
  for(const b of document.querySelectorAll('[data-scopes-toggle]')){
   b.setAttribute('aria-pressed',String(wantOpen));
  }
 }

 function setSizeVars(w,h){
  widthPx=Math.round(Math.max(280,Math.min(620,w)));
  heightPx=Math.round(Math.max(170,Math.min(480,h)));
  for(const ref of [movieRefs,colorRefs]){
   if(!ref?.container)continue;
   ref.container.style.setProperty('--scopes-width',widthPx+'px');
   ref.container.style.setProperty('--scopes-height',heightPx+'px');
  }
 }

 function buildDockContent(dock){
  const head=node('header','scopes-dock-head');
  const title=node('strong','scopes-dock-title','Scopes');
  const target=node('span','scopes-target');
  const close=node('button','scopes-close');
  close.type='button';
  close.setAttribute('aria-label','Close video scopes');
  close.title='Close video scopes';
  close.append(typeof deskGlyph==='function'?deskGlyph(CLOSE_PATH):document.createTextNode('×'));
  close.onclick=()=>toggle(false);
  head.append(title,target,close);
  const mount=node('div','scopes-mount');
  dock.replaceChildren(head,mount);
  return {target,mount};
 }

 function bindResizer(resizer,container,dock,hasLeftBin){
  if(!resizer||resizer.dataset.scopesBound)return;
  resizer.dataset.scopesBound='1';
  const vertical=()=>getComputedStyle(resizer).cursor==='ns-resize';
  const clampW=w=>{
   const cw=container.getBoundingClientRect().width||innerWidth;
   const bin=hasLeftBin&&hasLeftBin()?264:0;
   const max=Math.max(280,Math.min(620,Math.floor(cw-260-5-bin)));
   return Math.round(Math.max(280,Math.min(max,w)));
  };
  const clampH=h=>{
   const ch=container.getBoundingClientRect().height||innerHeight;
   const max=Math.max(220,Math.min(480,Math.floor(ch-160)));
   return Math.round(Math.max(170,Math.min(max,h)));
  };
  const syncAria=()=>{
   const v=vertical();
   resizer.setAttribute('aria-orientation',v?'horizontal':'vertical');
   resizer.setAttribute('aria-valuenow',String(v?heightPx:widthPx));
   resizer.setAttribute('aria-valuemin',String(v?170:280));
   resizer.setAttribute('aria-valuemax',String(v?480:620));
  };
  resizer.onkeydown=e=>{
   const v=vertical();
   if(!v&&['ArrowLeft','ArrowRight','Home','End'].includes(e.key)){
    e.preventDefault();
    const next=e.key==='Home'?280:e.key==='End'?620:widthPx+(e.key==='ArrowLeft'?16:-16);
    setSizeVars(clampW(next),heightPx);syncAria();savePrefs({width:widthPx});
   }else if(v&&['ArrowUp','ArrowDown','Home','End'].includes(e.key)){
    e.preventDefault();
    const next=e.key==='Home'?170:e.key==='End'?480:heightPx+(e.key==='ArrowUp'?16:-16);
    setSizeVars(widthPx,clampH(next));syncAria();
   }
  };
  resizer.onpointerdown=e=>{
   if(e.button!==0)return;
   e.preventDefault();
   resizer.setPointerCapture(e.pointerId);
   const isVert=vertical();
   const startX=e.clientX,startY=e.clientY,startW=widthPx,startH=heightPx;
   resizer.classList.add('dragging');
   resizer.onpointermove=m=>{
    if(isVert)setSizeVars(widthPx,clampH(startH+startY-m.clientY));
    else setSizeVars(clampW(startW+startX-m.clientX),heightPx);
    syncAria();
   };
   const end=()=>{
    resizer.onpointermove=null;resizer.onpointerup=null;resizer.onpointercancel=null;
    resizer.classList.remove('dragging');
    if(!isVert)savePrefs({width:widthPx});
    if(typeof editorDesk!=='undefined')editorDesk.refit?.();
   };
   resizer.onpointerup=end;
   resizer.onpointercancel=end;
  };
  syncAria();
 }

 function hostForMovie(root,viewer,resizer,dock){
  if(!root||!viewer||!resizer||!dock)return;
  const parts=buildDockContent(dock);
  movieRefs={root,container:viewer,resizer,dock,...parts};
  const p=prefs();
  setSizeVars(p.width,heightPx);
  bindResizer(resizer,viewer,dock,()=>!root.classList.contains('hide-media'));
 }

 function setupColorDock(){
  const stage=$('colorStage'),resizer=$('colorScopesResize'),dock=$('colorScopes');
  if(!stage||!resizer||!dock)return;
  const parts=buildDockContent(dock);
  colorRefs={container:stage,resizer,dock,...parts};
  const p=prefs();
  setSizeVars(p.width,heightPx);
  bindResizer(resizer,stage,dock,null);
 }

 function hideDocks(skip){
  let movieChanged=false;
  if(skip!=='movie'&&movieRefs){
   movieChanged=movieRefs.root.classList.contains('with-scopes');
   movieRefs.root.classList.remove('with-scopes');
   movieRefs.resizer.hidden=true;
   movieRefs.dock.hidden=true;
  }
  if(skip!=='color'&&colorRefs){
   colorRefs.container.classList.remove('with-scopes');
   colorRefs.resizer.hidden=true;
   colorRefs.dock.hidden=true;
  }
  if(skip!=='panel'&&typeof panels!=='undefined'&&panels.kind()==='scopes'){
   migrating=true;
   try{panels.hide(false);}finally{migrating=false;}
  }
  if(movieChanged&&typeof editorDesk!=='undefined')editorDesk.refit?.();
 }

 function onPanelClose(){
  if(migrating)return;
  wantOpen=false;
  currentHost=null;
  currentEl=null;currentLive=false;currentGradeKey='';
  if(inst){inst.stop();inst.setSource(null);}
  paintButtons();
 }

 function ensurePanelBody(){
  if(panelRefs)return panelRefs;
  const body=node('div','scopes-panel-body');
  const target=node('div','scopes-target-bar');
  const mount=node('div','scopes-mount');
  body.append(target,mount);
  panelRefs={body,target,mount};
  return panelRefs;
 }

 function mountHost(kind){
  if(!inst)return null;
  if(kind==='movie'){
   if(!movieRefs)return null;
   if(currentHost==='movie'&&inst.element.parentNode===movieRefs.mount&&!movieRefs.dock.hidden)return movieRefs;
   hideDocks('movie');
   movieRefs.root.classList.add('with-scopes');
   movieRefs.resizer.hidden=false;
   movieRefs.dock.hidden=false;
   movieRefs.mount.append(inst.element);
   currentHost='movie';
   if(typeof editorDesk!=='undefined')editorDesk.refit?.();
   return movieRefs;
  }
  if(kind==='color'){
   if(!colorRefs)setupColorDock();
   if(!colorRefs)return null;
   if(currentHost==='color'&&inst.element.parentNode===colorRefs.mount&&!colorRefs.dock.hidden)return colorRefs;
   hideDocks('color');
   colorRefs.container.classList.add('with-scopes');
   colorRefs.resizer.hidden=false;
   colorRefs.dock.hidden=false;
   colorRefs.mount.append(inst.element);
   currentHost='color';
   return colorRefs;
  }
  if(kind==='panel'){
   const refs=ensurePanelBody();
   if(currentHost==='panel'&&panels.kind()==='scopes'&&inst.element.parentNode===refs.mount)return refs;
   hideDocks('panel');
   refs.mount.append(inst.element);
   panels.utility('scopes','Video scopes',refs.body,{ownKeys:true},onPanelClose);
   currentHost='panel';
   return refs;
  }
  return null;
 }

 function paintSolid(color,bg,opacity){
  if(!solidCanvas){
   solidCanvas=document.createElement('canvas');
   solidCanvas.width=64;solidCanvas.height=36;
  }
  const key=[color,bg,opacity].join('|');
  if(key===lastSolidKey)return solidCanvas;
  lastSolidKey=key;
  const ctx=solidCanvas.getContext('2d');
  ctx.globalAlpha=1;ctx.fillStyle=bg||'#000000';ctx.fillRect(0,0,64,36);
  ctx.globalAlpha=Math.max(0,Math.min(1,Number(opacity??1)));
  ctx.fillStyle=color||'#000000';ctx.fillRect(0,0,64,36);
  ctx.globalAlpha=1;
  return solidCanvas;
 }

 function monitorSource(labelFallback){
  const live=$('livePreviewImg');
  if(state.preview?.obs_live){
   if(live&&!live.hidden&&live.getAttribute('src'))return {element:live,live:true,grade:null,label:state.studio?.active_scene||'Program'};
   const hold=$('previewHold');
   if(hold&&!hold.hidden&&hold.width>0&&hold.height>0)return {element:hold,live:false,grade:null,label:'Last frame'};
   return {element:null,live:false,grade:null,label:'No signal'};
  }
  const sample=$('landscape');
  if(sample&&sample.width>0&&sample.height>0){if(typeof idleLandscape==='function')idleLandscape();return {element:sample,live:false,grade:null,label:labelFallback||'Sample preview'};}
  return {element:null,live:false,grade:null,label:''};
 }

 function resolveSource(){
  const room=state.room;
  if(room==='edit'&&activeMovie()){
   return typeof editorDesk.scopeSource==='function'?editorDesk.scopeSource():{element:null,live:false,grade:null,label:''};
  }
  if(room==='color'){
   if(typeof grading!=='undefined'&&grading.onFile()){
    const player=$('clipPlayer');
    if(state.clipPath&&player&&!player.hidden)return {element:player,live:false,grade:grading.currentMatrix?.()||null,label:baseName(state.clipPath)};
    return {element:null,live:false,grade:null,label:''};
   }
   const m=monitorSource('Sample preview');
   return {...m,grade:colorRoomGrade(!!state.preview?.obs_live,typeof grading!=='undefined'?grading.currentMatrix?.():null)};
  }
  if(room==='edit'){
   const player=$('clipPlayer');
   if(state.clipPath&&player&&!player.hidden){
    const fg=typeof grading!=='undefined'?grading.fileGrade(state.clipPath):null;
    return {element:player,live:false,grade:gradeMatrix(fg,grading.matrix),label:baseName(state.clipPath)};
   }
   return monitorSource('Sample preview');
  }
  if(room==='design'){
   const ds=$('designStream');
   if(ds&&!ds.hidden&&ds.getAttribute('src'))return {element:ds,live:true,grade:null,label:sceneDesk.scene()?.name||'Scene'};
   return {element:null,live:false,grade:null,label:sceneDesk.scene()?.name||'Scene'};
  }
  if(room==='inputs'||room==='live')return monitorSource('Sample preview');
  return {element:null,live:false,grade:null,label:''};
 }

 function applySource(){
  if(!inst||!wantOpen)return;
  const src=resolveSource()||{element:null,live:false,grade:null,label:''};
  const target=src.solid?paintSolid(src.solid,src.background,src.opacity):src.element||null;
  const ref=currentHost==='movie'?movieRefs:currentHost==='color'?colorRefs:panelRefs;
  if(ref?.target){
   const label=src.label||'';
   if(ref.target.textContent!==label){ref.target.textContent=label;ref.target.title=label;}
  }
  const live=!!src.live;
  const grade=src.grade||null;
  const gradeKey=grade?grade.join(','):'';
  const elChanged=target!==currentEl||live!==currentLive;
  const gradeChanged=gradeKey!==currentGradeKey;
  if(elChanged){
   currentEl=target;currentLive=live;
   inst.setSource(target,{live});
  }
  if(gradeChanged){
   currentGradeKey=gradeKey;
   inst.setGrade(grade);
  }
 }

 function sync(){
  paintButtons();
  if(!wantOpen||!inst)return;
  const kind=currentKind();
  if(kind==='none'){
   hideDocks(null);
   currentHost=null;
   inst.stop();
   return;
  }
  if(!mountHost(kind))return;
  inst.start();
  applySource();
 }

 async function ensureInstance(){
  if(inst)return inst;
  if(loading)return modPromise.then(()=>inst);
  loading=true;
  try{
   const mod=await loadScopes();
   if(inst)return inst;
   const p=prefs();
   setSizeVars(p.width,heightPx);
   const scratch=document.createElement('div');
   inst=mod.createScopes(scratch,{
    mode:p.mode,
    range:p.range,
    brightness:p.brightness,
    onchange:next=>savePrefs(next),
   });
   return inst;
  }finally{loading=false;}
 }

 async function toggle(force){
  const next=typeof force==='boolean'?force:!wantOpen;
  if(!next){
   wantOpen=false;
   hideDocks(null);
   currentHost=null;currentEl=null;currentLive=false;currentGradeKey='';
   if(inst){inst.stop();inst.setSource(null);}
   paintButtons();
   return false;
  }
  if(['audio','deliver','plugins'].includes(state.room))showRoom('color');
  wantOpen=true;
  paintButtons();
  try{
   await ensureInstance();
   if(!wantOpen)return false;
   sync();
   return true;
  }catch(e){
   wantOpen=false;
   paintButtons();
   if(typeof toast==='function')toast('Video scopes could not start: '+(e?.message||e));
   return false;
  }
 }

 function room(){
  if(wantOpen)sync();
  else paintButtons();
 }

 function commands(add){
  add('Video scopes','Edit',()=>toggle(),'waveform|parade|rgb parade|vectorscope|histogram|clipping|exposure|skin line|scopes|lumetri|color meter');
 }

 function install(){
  if(installed||typeof panels!=='undefined'&&panels.mode)return;
  installed=true;
  setupColorDock();
  const colorBtn=$('colorScopesToggle');
  if(colorBtn)colorBtn.onclick=()=>toggle();
  const util=$('utility');
  if(util){
   util.addEventListener('keydown',e=>{
    if(e.key==='Escape'&&!e.defaultPrevented&&typeof panels!=='undefined'&&panels.kind()==='scopes'){
     e.preventDefault();toggle(false);
    }
   });
  }
  paintButtons();
 }

 function destroy(){
  wantOpen=false;
  hideDocks(null);
  currentHost=null;currentEl=null;currentLive=false;currentGradeKey='';
  if(inst){inst.destroy();inst=null;}
 }

 return {
  install,hostForMovie,toggle,sync,room,commands,destroy,
  isOpen:()=>wantOpen,
  instance:()=>inst,
  model,
 };
})();
if(typeof module!=='undefined'&&module.exports)module.exports=scopesDesk;
