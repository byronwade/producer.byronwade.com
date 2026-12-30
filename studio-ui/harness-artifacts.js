'use strict';
// Dynamic Artifact Runtime: bridges all 23 artifact kinds across native
// Producer rooms (`design`, `edit`, `live`, `inputs`, `color`, `audio`,
// `deliver`) and Phase-1 structured editors (`harnessEditors`).
// Supports tabs, side-by-side split layout, fullscreen, detached window
// delegation, saved Workspace Arrangements, and cross-artifact drag-and-drop.
const harnessArtifacts=(()=>{
 const openDocs=new Map(); // artifactId -> full doc
 let cleanupPrimary=null,cleanupSecondary=null,full=false;

 const ROOM_TO_KIND={
  edit:'video_timeline',
  design:'scene_canvas',
  live:'live_production',
  inputs:'camera_control',
  color:'color_grading',
  audio:'audio_mixer',
  deliver:'render_preview',
 };

 function hostEl(){return $('artifactHost');}
 function secondaryEl(){return $('artifactSecondary');}

 function syncLayoutFlags(){
  const root=document.documentElement;
  const view=harnessClient.state.activeView;
  const activeDoc=openDocs.get(harnessClient.state.activeArtifactId);
  const isHarnessEditor=view==='artifact'&&!!activeDoc&&harnessClient.kindMeta(activeDoc.kind).editor==='harness';
  if(harnessClient.state.split&&!harnessClient.state.secondaryArtifactId)harnessClient.state.split=false;
  const hasSplit=view==='artifact'&&!!harnessClient.state.split&&!!harnessClient.state.secondaryArtifactId&&openDocs.has(harnessClient.state.secondaryArtifactId);
  root.dataset.harnessView=view;
  root.classList.toggle('harness-artifact-custom',isHarnessEditor);
  root.classList.toggle('harness-split',hasSplit);
  root.classList.toggle('harness-artifact-full',full&&view==='artifact');
  const ratio=harnessClient.state.splitRatio||0.54;
  root.style.setProperty('--artifact-split',(ratio*100).toFixed(1)+'%');
  const sec=secondaryEl();
  if(sec)sec.hidden=!hasSplit;
  const host=hostEl();
  if(host)host.hidden=!isHarnessEditor;
  const hub=$('harnessHub'),home=$('chatHomeHeader');
  const isHub=['activity','productions','library','team','automations','workspaces','connections'].includes(view);
  if(hub){hub.hidden=!isHub;hub.classList.toggle('active',isHub);}
  if(home)home.hidden=view!=='chat';
  const splitBtn=$('artifactSplitToggle');
  if(splitBtn){
   splitBtn.setAttribute('aria-pressed',String(hasSplit));
   splitBtn.hidden=view!=='artifact';
  }
  const arrBtn=$('artifactArrangeBtn');
  if(arrBtn)arrBtn.hidden=view!=='artifact';
  const fullBtn=$('artifactFullBtn');
  if(fullBtn){
   fullBtn.setAttribute('aria-pressed',String(full));
   fullBtn.hidden=view!=='artifact';
  }
 }

 async function renderSecondary(){
  if(cleanupSecondary){cleanupSecondary();cleanupSecondary=null;}
  const sec=secondaryEl();
  if(!sec)return;
  const show=harnessClient.state.activeView==='artifact'&&harnessClient.state.split&&harnessClient.state.secondaryArtifactId;
  sec.hidden=!show;
  if(!show){sec.replaceChildren();return;}
  const doc=openDocs.get(harnessClient.state.secondaryArtifactId);
  if(!doc){sec.hidden=true;sec.replaceChildren();return;}
  const bar=node('div','ha-sec-bar');
  bar.append(
   node('span','ha-sec-title',doc.title),
   button('Swap','Swap split panes',()=>{
    const p=harnessClient.state.activeArtifactId;
    harnessClient.state.activeArtifactId=doc.id;
    if(p&&openDocs.has(p)){
     harnessClient.state.secondaryArtifactId=p;
    }else{
     harnessClient.state.split=false;
     harnessClient.state.secondaryArtifactId=null;
    }
    mountActive();
   }),
   button('Close','Close split pane',closeSplit)
  );
  const body=node('div','ha-sec-body');
  sec.replaceChildren(bar,body);
  cleanupSecondary=harnessEditors.mount(body,doc)||null;
 }

 function mountActive(){
  if(cleanupPrimary){cleanupPrimary();cleanupPrimary=null;}
  if(cleanupSecondary){cleanupSecondary();cleanupSecondary=null;}
  const doc=openDocs.get(harnessClient.state.activeArtifactId);
  const el=hostEl();
  if(!doc||!el){
   syncLayoutFlags();
   renderSecondary();
   if(typeof studioTabs!=='undefined')studioTabs.sync();
   return;
  }
  const meta=harnessClient.kindMeta(doc.kind);
  if(meta.editor==='harness'){
   el.hidden=false;
   cleanupPrimary=harnessEditors.mount(el,doc)||null;
  }else{
   el.hidden=true;
   if(meta.editor==='native-animation'&&typeof animationDesk!=='undefined'){
    showRoom('edit',true);
    animationDesk.open?.();
   }else if(meta.studio_room){
    showRoom(meta.studio_room,true);
   }
  }
  syncLayoutFlags();
  renderSecondary();
  if(typeof studioTabs!=='undefined')studioTabs.sync();
 }

 async function openArtifact(id,{split=false}={}){
  if(typeof filmDesk!=='undefined'&&filmDesk.flush)await filmDesk.flush(id);
  const fetcher=()=>harnessClient.call('artifacts','get',{id});
  const doc=typeof harnessEditors!=='undefined'&&harnessEditors.loadSerialized
   ?await harnessEditors.loadSerialized(id,()=>openDocs.get(id)||null,d=>openDocs.set(d.id,d),fetcher)
   :(await fetcher()).artifact;
  openDocs.set(doc.id,doc);
  if(split&&(harnessClient.state.activeArtifactId||harnessClient.state.activeView==='artifact')&&harnessClient.state.activeArtifactId!==doc.id){
   harnessClient.state.split=true;
   harnessClient.state.secondaryArtifactId=doc.id;
  }else{
   if(harnessClient.state.secondaryArtifactId===doc.id){
    harnessClient.state.split=false;
    harnessClient.state.secondaryArtifactId=null;
   }
   harnessClient.state.activeArtifactId=doc.id;
  }
  harnessClient.state.activeView='artifact';
  if(typeof harnessShell!=='undefined')harnessShell.setView('artifact');
  mountActive();
  if(typeof harnessShell!=='undefined')harnessShell.dockChatForArtifact();
  return doc;
 }

 function revealNative(kind,meta,opts={}){
  if(opts.split){
   const currentId=harnessClient.state.activeArtifactId;
   if(currentId&&openDocs.has(currentId)){
    harnessClient.state.split=true;
    harnessClient.state.secondaryArtifactId=currentId;
   }
  }
  harnessClient.state.activeArtifactId=null;
  if(cleanupPrimary){cleanupPrimary();cleanupPrimary=null;}
  const el=hostEl();if(el)el.hidden=true;
  harnessShell.setView('artifact');
  if(meta.editor==='native-animation'){
   showRoom('edit',true);
   if(typeof animationDesk!=='undefined')animationDesk.open?.();
  }else{
   showRoom(meta.studio_room||'edit',true);
  }
  if(typeof harnessShell!=='undefined')harnessShell.dockChatForArtifact();
  syncLayoutFlags();
  renderSecondary();
  return {kind,title:meta.label,native:true};
 }

 async function createAndOpen(kind,{title='',state=undefined,split=false,createdBy='user'}={}){
  const meta=harnessClient.kindMeta(kind);
  if(meta.editor==='hub-library'){
   harnessShell.setView('library');
   return {kind,title:'Library'};
  }
  if((meta.editor==='native'||meta.editor==='native-animation')&&!state){
   return revealNative(kind,meta,{split});
  }
  const prodId=typeof projectDesk!=='undefined'?projectDesk.summary?.()?.id||null:null;
  const res=await harnessClient.call('artifacts','create',{
   kind,
   title:title||meta.label,
   state,
   production_id:prodId,
   workspace_id:harnessClient.state.activeWorkspaceId,
   created_by:createdBy,
  });
  await harnessClient.refreshArtifacts();
  return openArtifact(res.artifact.id,{split});
 }

 async function openKind(kind,opts={}){
  const meta=harnessClient.kindMeta(kind);
  if(meta.editor==='hub-library')return harnessShell.setView('library');
  if(meta.editor==='native'||meta.editor==='native-animation'){
   return revealNative(kind,meta,opts);
  }
  const want=(opts.title||'').trim().toLowerCase();
  const filmView={script_document:'script',storyboard:'board',shot_list:'shots'}[kind];
  if(filmView&&!opts.forceNew&&!opts.split&&!want&&(kind==='script_document'||filmDesk.recent()))return filmDesk.open(filmView);
  const existing=harnessClient.state.artifacts.find(a=>a.kind===kind&&(!want||String(a.title||'').trim().toLowerCase()===want)&&(!filmView||
   ((a.workspace_id||null)===(harnessClient.state.activeWorkspaceId||null)&&
    (a.production_id||null)===(typeof projectDesk!=='undefined'?projectDesk.summary?.()?.id||null:null))));
  if(existing&&!opts.forceNew)return openArtifact(existing.id,opts);
  return createAndOpen(kind,opts);
 }

 function openForRoom(room){
  harnessClient.state.activeArtifactId=null;
  if(cleanupPrimary){cleanupPrimary();cleanupPrimary=null;}
  const el=hostEl();if(el)el.hidden=true;
  if(typeof harnessShell!=='undefined')harnessShell.setView('artifact');
  else{
   harnessClient.state.activeView='artifact';
   syncLayoutFlags();
   if(typeof studioTabs!=='undefined')studioTabs.sync();
  }
  renderSecondary();
 }

 function closeSplit(){
  harnessClient.state.split=false;
  harnessClient.state.secondaryArtifactId=null;
  syncLayoutFlags();
  renderSecondary();
 }

 function toggleSplit(){
  if(!harnessClient.state.split){
   const currentId=harnessClient.state.activeArtifactId;
   const other=harnessClient.state.artifacts.find(a=>a.id!==currentId&&harnessClient.kindMeta(a.kind).editor==='harness');
   if(other){
    openArtifact(other.id,{split:true});
    return;
   }
   createAndOpen('script_document',{title:'Script notes',split:true});
   return;
  }
  closeSplit();
 }

 function toggleFull(){
  full=!full;
  syncLayoutFlags();
 }

 function openArrangementsMenu(anchor){
  const list=harnessClient.state.arrangements||[];
  const items=[
   {text:'Save current arrangement…',run:()=>saveArrangementPrompt()},
   ...(list.length?[null,{heading:'Saved arrangements'},...list.map(a=>({
    text:a.name,
    run:()=>recallArrangement(a)
   }))]:[]),
  ];
  appMenu.open(anchor,items,'Workspace arrangements','end');
 }

 function saveArrangementPrompt(){
  const wrap=node('div','simple-form');
  const inp=node('input');inp.placeholder='e.g. Edit + Script';inp.maxLength=64;
  const save=button('Save arrangement','Save arrangement',guarded(async()=>{
   const name=inp.value.trim();if(!name)return inp.focus();
   const primary=openDocs.get(harnessClient.state.activeArtifactId);
   const secondary=openDocs.get(harnessClient.state.secondaryArtifactId);
   const tabs=(typeof studioTabs!=='undefined'?studioTabs.list():[]).map(t=>({kind:t.place==='artifact'?t.kind:ROOM_TO_KIND[t.place]||t.place,id:t.artifactId||null,title:t.name}));
   await harnessClient.call('artifacts','save_arrangement',{
    name,tabs,
    primary:primary?{kind:primary.kind,id:primary.id,title:primary.title}:null,
    secondary:secondary?{kind:secondary.kind,id:secondary.id,title:secondary.title}:null,
    split_ratio:harnessClient.state.splitRatio,
    chat_open:!$('aiPanel').hidden,
   });
   await harnessClient.refreshArrangements();
   closeModal();toast('Saved arrangement “'+name+'”');
  }));
  save.className='commit';
  wrap.append(roomTools.field('Name',inp),save);
  modal('Save workspace arrangement',wrap,{width:360});
  inp.focus();
 }

 async function recallArrangement(a){
  harnessClient.state.splitRatio=a.split_ratio||0.54;
  harnessClient.savePrefs();
  if(a.primary?.id)await openArtifact(a.primary.id);
  else if(a.primary?.kind)await openKind(a.primary.kind);
  if(a.secondary?.id)await openArtifact(a.secondary.id,{split:true});
  if(typeof toggleAI==='function')toggleAI(!!a.chat_open);
  toast('Loaded arrangement “'+a.name+'”');
 }

 function install(){
  const splitBtn=$('artifactSplitToggle');
  const arrBtn=$('artifactArrangeBtn');
  const fullBtn=$('artifactFullBtn');
  const divider=$('artifactDivider');
  if(splitBtn)splitBtn.onclick=guarded(toggleSplit);
  if(arrBtn)arrBtn.onclick=()=>openArrangementsMenu(arrBtn);
  if(fullBtn)fullBtn.onclick=toggleFull;
  if(divider){
   let drag=null;
   const splitRect=()=>{
    const host=$('artifactHost');
    const primary=host&&!host.hidden?host:$('workspace');
    const sec=$('artifactSecondary');
    const a=primary.getBoundingClientRect();
    const b=sec&&!sec.hidden?sec.getBoundingClientRect():a;
    const left=Math.min(a.left,b.left);
    return {left,width:Math.max(1,Math.max(a.right,b.right)-left)};
   };
   divider.onpointerdown=e=>{
    drag=splitRect();
    divider.setPointerCapture(e.pointerId);
   };
   divider.onpointermove=e=>{
    if(!drag)return;
    const ratio=Math.max(0.25,Math.min(0.75,(e.clientX-drag.left)/drag.width));
    harnessClient.state.splitRatio=ratio;
    document.documentElement.style.setProperty('--artifact-split',(ratio*100).toFixed(1)+'%');
   };
   divider.onpointerup=()=>{if(drag){drag=null;harnessClient.savePrefs();}};
  }
  syncLayoutFlags();
 }

 return {
  install,openArtifact,createAndOpen,openKind,openForRoom,
  toggleSplit,closeSplit,toggleFull,syncLayoutFlags,saveArrangementPrompt,recallArrangement,
  getDoc:id=>openDocs.get(id),
  activeDoc:()=>openDocs.get(harnessClient.state.activeArtifactId)||null,
  openDocs:()=>[...openDocs.values()],
  ROOM_TO_KIND,
 };
})();
