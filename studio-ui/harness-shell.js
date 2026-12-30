'use strict';
// Primary navigation, workflow launcher, conversation home
// and all primary destination hubs (Activity, Productions, Library, Team,
// Automations, Workspaces, Connections). Built strictly with DOM helpers
// to honor CSP (`script-src 'self'`, zero inline handlers/HTML).
const harnessShell=(()=>{
 const HUB_VIEWS=['chat','activity','productions','library','team','automations','workspaces','connections'];
 let libFilter={query:'',kind:'all',provenance:'all',dupes:false};
 let actFilter='all';
 let selectedWsId=null;
 let selectedAssetId=null;
 let installed=false;
 const deletedChatIds=new Set();

 function hubEl(){return $('harnessHub');}

 function updateNavCurrent(view){
  const map={
   chat:'studioHome',
   activity:'navActivity',
   productions:'navProductions',
   library:'navLibrary',
   team:'navTeam',
   automations:'navAutomations',
   workspaces:'navWorkspaces',
   connections:'navConnections',
   prompter:'navPrompter',
  };
  for(const [k,id] of Object.entries(map)){
   const el=$(id);
   if(el)el.setAttribute('aria-current',view===k?'page':'false');
  }
 }

 function dockChatForArtifact(){
  if($('aiPanel').hidden&&typeof toggleAI==='function'){
   // Keep user's explicit chat preference; only clear centered home styling.
  }
  document.documentElement.classList.remove('harness-chat-home');
  if(typeof applyLayout==='function'&&state.settings)applyLayout();
 }

 async function setView(view){
  if(typeof settingsPage!=='undefined')settingsPage.leave();
  if(['artifact','chat','prompter'].includes(view))hubRequest++;
  const previous=harnessClient.state.activeView;
  const changed=previous!==view;
  harnessClient.state.activeView=view;
  document.documentElement.dataset.harnessView=view;
  document.documentElement.classList.toggle('harness-chat-home',view==='chat');
  updateNavCurrent(view);
  updateShortcuts(view);
  // Before anything that waits: it must not cover the page that comes next.
  prompterDesk.sync(view);
  const hub=hubEl();
  const isHub=HUB_VIEWS.includes(view)&&view!=='chat';
  if(hub){
   hub.hidden=!isHub;
   if(changed)hub.scrollTop=0;
   hub.classList.toggle('active',isHub);
  }
  const home=$('chatHomeHeader');
  if(home)home.hidden=view!=='chat';
  if(view==='chat'){
   if(typeof applyLayout==='function'&&state.settings)applyLayout();
   renderChatHome();
   $('chatPrompt')?.focus({preventScroll:true});
  }else if(view==='artifact'){
   if(typeof applyLayout==='function'&&state.settings)applyLayout();
  }else{
   if((!previous||previous==='chat'||previous==='artifact')&&state.settings)applyLayout();
   if(isHub)await renderHub(view);
  }
  harnessArtifacts.syncLayoutFlags();
  if(typeof studioTabs!=='undefined')studioTabs.sync();
 }

 // Pictures here are interface art only. Never resolve or decode user media
 // for the start page, the project list, or the library index.
 const marks={
  close:'M6 6l12 12M18 6 6 18',
  prompter:'M4 4h16v12H4zM9 20h6M12 16v4M7 7.5h6M7 10h10M7 12.5h8',
  home:'M3 10l9-7 9 7v10h-6v-6H9v6H3z',
  grid:'M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z',
  animate:'M4 14a7 7 0 1 1 7 7H4zM8 14a3 3 0 1 1 3 3H8zM14 4h6v6',
  plus:'M12 5v14M5 12h14',
  right:'M4 12h15m-6-6 6 6-6 6',
  down:'m6 9 6 6 6-6',
  close:'M6 6l12 12m0-12L6 18',
  film:'M3 5h18v14H3zM7 5v14M17 5v14M3 10h4m10 0h4M3 14h4m10 0h4',
  clapper:'M3 9h18v11H3zM3 9 2 5l18-3 1 4zM7 4l3 4m3-5 3 4',
  workspace:'m12 3 10 5-10 5L2 8zM2 12l10 5 10-5M2 16l10 5 10-5',
  refresh:'M20 10a8 8 0 1 0 0 5m0-11v6h-6',
  search:'M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0zM15 15l6 6',
  folder:'M3 6a1 1 0 0 1 1-1h5l2 2h9a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1z',
  audio:'M3 10v4m4-8v12m5-15v18m5-15v12m4-8v4',
  image:'M3 4h18v16H3zM3 16l5-6 5 6 3-3 5 5M16 8h.1',
  model:'m12 2 9 5v10l-9 5-9-5V7zM3 7l9 5 9-5m-9 5v10',
  script:'M5 3h10l4 4v14H5zM9 10h6m-6 4h6m-6 4h3',
  edit:'M4 17 16 5l3 3L7 20H4zM14 7l3 3M12 20h8',
  clock:'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0zM12 6v6l4 2',
  cut:'M9 7a3 3 0 1 1-6 0 3 3 0 1 1 6 0zm0 10a3 3 0 1 1-6 0 3 3 0 1 1 6 0zM8 9l12 10M8 15 20 5',
  monitor:'M3 4h18v13H3zM12 17v3m-5 0h10M6 11h3l2-4 3 7 2-3h2',
  render:'M4 9v11h16V9M12 15V3M7 8l5-5 5 5',
  mic:'M9 5a3 3 0 0 1 6 0v6a3 3 0 0 1-6 0zM5 10v1a7 7 0 0 0 14 0v-1M12 18v3',
  sliders:'M4 6h5m4 0h7M9 4v4m-5 4h10m4 0h2M14 10v4M4 18h3m4 0h9M7 16v4',
  color:'M18 12a6 6 0 1 1-12 0 6 6 0 1 1 12 0zM12 6v12a6 6 0 0 1 0-12zM12 2v1m0 18v1M2 12h1m18 0h1M5 5l1 1m12 12 1 1M5 19l1-1M18 6l1-1',
  camera:'M3 6h12v12H3zM15 10l6-3v10l-6-3',
  light:'M9 17c0-3-4-3-4-8a7 7 0 0 1 14 0c0 5-4 5-4 8zM10 21h4',
  link:'M10 14l4-4m-6 1-2 2a4 4 0 0 0 6 6l2-2m2-4 2-2a4 4 0 0 0-6-6l-2 2',
  signal:'M8 8a6 6 0 0 0 0 8M5 5a10 10 0 0 0 0 14M16 8a6 6 0 0 1 0 8m3-11a10 10 0 0 1 0 14M14 12a2 2 0 1 1-4 0 2 2 0 1 1 4 0z',
  chat:'M3 5h18v12H9l-5 4v-4H3zM7 10h10m-10 3h6',
  memory:'M5 3h14v18l-7-5-7 5z',
  system:'M5 4h14v16H5zM8 8h8m-8 4h8m-8 4h4',
 };
 function mark(name){return deskGlyph(marks[name]||marks.folder);}
 function withMark(b,name){b.prepend(mark(name));return b;}
 function still(scene){
  const frame=node('span','hh-still');
  frame.dataset.still=scene;
  frame.setAttribute('aria-hidden','true');
  return frame;
 }
 function startPanel(scene,title,detail,action){
  const panel=node('section','hh-begin');
  const text=node('div','hh-begin-copy');
  text.append(node('h2','',title),node('p','muted',detail));
  if(action)text.append(action);
  panel.append(still(scene),text);
  return panel;
 }

 // Opening a tool is local navigation. In particular, a step on the Stream
 // page must never dispatch a chat message or start an output.
 const launches={
  live:['Live studio','signal',()=>showRoom('live'),'Open switcher'],
  show:['Set up a show','monitor',()=>streamSetup.open(),'Plan a countdown and break screens'],
  scenes:['Scenes','workspace',()=>showRoom('design'),'Position sources and overlays'],
  devices:['Camera & mic','camera',()=>showRoom('inputs'),'Choose video and audio inputs'],
  audio:['Audio mixer','audio',()=>showRoom('audio'),'Check levels and routing'],
  channels:['Channels & chat','chat',()=>{
   if(!native)return studioHeader.outputs(true);
   showRoom('live');
   return channelDesk.open();
  },'Review stream destinations'],
  prompter:['Teleprompter','prompter',()=>setView('prompter'),'Read your script from any screen'],
  motion:['Animation','animate',async()=>{
   // Animation can be mounted behind Home. Bring its existing draft back.
   if(animationDesk.active())harnessArtifacts.openForRoom('edit');
   await studioSidebar.animate();
  },'Open animator'],
  draw:['Illustrate','edit',()=>harnessArtifacts.openKind('vector_illustration')],
  board:['Storyboard','image',()=>harnessArtifacts.openKind('storyboard')],
  space:['3D scene','model',()=>harnessArtifacts.openKind('scene_3d')],
  script:['Screenplay','script',()=>filmDesk.open()],
  shots:['Shot list','image',()=>harnessArtifacts.openKind('shot_list')],
  film:['Film','film',()=>filmDesk.open(),'Direct a film'],
  timeline:['Timeline','film',()=>studioSidebar.film()],
  clip:['Edit a clip','cut',()=>studioSidebar.edit()],
  studio3d:['3D Studio','model',()=>workflowStudio.open('cinematic-3d-studio'),'Open 3D Studio'],
  aiworkflows:['AI workflows','sliders',()=>setView('automations'),'Edit AI pipelines & guardrails'],
  color:['Color','color',()=>showRoom('color')],
  deliver:['Deliver','render',()=>showRoom('deliver')],
 };
 const workflows={
  stream:{label:'Stream',main:'live',short:['show','audio'],tools:['show','scenes','devices','audio','channels','prompter'],kind:'livestream'},
  animate:{label:'Animate',main:'motion',short:['draw','board'],tools:['draw','board','script','space','scenes','deliver'],kind:'animated_film'},
  film:{label:'Film',main:'film',short:['board','timeline'],tools:['script','board','shots','timeline','color','deliver'],kind:'feature_film'},
  studio3d:{label:'3D Studio',main:'studio3d',short:['space','aiworkflows'],tools:['space','motion','board','aiworkflows','deliver'],kind:'game_cinematic'},
 };
 function hideSide(){
  if(document.documentElement.dataset.side==='over')studioSidebar.toggleSide();
 }
 function home(){
  hideSide();
  if(!$('chatList').hidden)showChatList(false);
  setView('chat');
  // Keep the current draft if this is already the blank conversation. When
  // returning from a thread, let the normal chat switcher save that thread.
  if($('chatThread').childElementCount)studioChats.create();
 }
 function updateShortcuts(view){
  // The selected discipline stays one click away while working. The overview
  // and small sidebars keep the same destinations in the tools menu instead.
  const group=$('studioShortcuts');
  if(!group)return;
  const mode=harnessClient.state.homeMode;
  const active=workflows[mode];
  group.hidden=!active||view==='chat';
  if(group.hidden)return;
  if(group.dataset.mode!==mode){
   group.dataset.mode=mode;
   group.setAttribute('aria-label',active.label+' tools');
   group.replaceChildren(node('span','ch-section',active.label+' tools'));
   for(const key of [active.main,...active.tools]){
    const [label,icon,run]=launches[key];
    const title=key===active.main?launches[key][3]:label;
    const b=withMark(button(title,title,()=>{hideSide();return run();}),icon);
    b.dataset.tool=key;
    group.append(b);
   }
  }
  const custom=harnessClient.state.artifacts.find(a=>a.id===harnessClient.state.activeArtifactId)?.kind;
  const documentTool={storyboard:'board',vector_illustration:'draw',image_canvas:'draw',script_document:'script',shot_list:'shots',ai_workflow:'studio3d'};
  const edit=animationDesk.active()?'motion':editorDesk.active()?'film':'clip';
  const roomTool={edit,live:'live',design:'scenes',audio:'audio',inputs:'devices',deliver:'deliver',color:'color'};
  const current=custom?documentTool[custom]:roomTool[state.room];
  for(const b of group.querySelectorAll('button')){
   b.setAttribute('aria-current',view==='artifact'&&b.dataset.tool===current?'page':'false');
  }
 }
 function toolsMenu(){
  const mode=harnessClient.state.homeMode;
  const item=key=>{
   const [text,icon,run]=launches[key];
   return {text,icon:mark(icon),run:()=>{hideSide();return run();}};
  };
  const active=workflows[mode];
  const others=Object.values(workflows).filter(w=>w!==active);
  const list=active?[item(active.main),...active.tools.map(item),null]:[];
  for(const w of others)list.push(item(w.main));
  if(!active?.tools.includes('prompter'))list.push(null,item('prompter'));
  list.push(null,{text:'Studio home',icon:mark('home'),run:home});
  appMenu.open($('studioTools'),list,'Studio tools');
 }
 function setupModes(){
  const modes=node('div','ch-modes');
  modes.setAttribute('role','group');
  modes.setAttribute('aria-label','Home layout');
  for(const [mode,label] of [['all','All'],...Object.entries(workflows).map(([key,w])=>[key,w.label])]){
   const b=button(label,label,()=>{
    if(harnessClient.state.homeMode===mode)return;
    harnessClient.state.homeMode=mode;
    harnessClient.savePrefs();
    renderChatHome();
    modes.parentElement.scrollTop=0;
   });
   b.dataset.mode=mode;
   if(mode!=='all')b.prepend(mark(launches[workflows[mode].main][1]));
   modes.append(b);
  }
  const browse=node('section','ch-browse');
  browse.setAttribute('aria-label','Studios');
  const strip=node('div','ch-strip');
  browse.append(modes,strip);
  $('chatForm').after(browse);
 }
 function workflowPanel(key,overview){
  const {main,short,tools}=workflows[key];
  const panel=node('section','ch-workflow');
  panel.dataset.workflow=key;
  const [name,symbol,run,primary]=launches[main];
  panel.setAttribute('aria-label',name);
  const lead=button('',name+' · '+primary,run);
  lead.dataset.launch=main;
  lead.className='ch-lead';
  const art=node('span','ch-landscape');
  art.setAttribute('aria-hidden','true');
  const title=node('span','ch-lead-name',name);
  title.prepend(mark(symbol));
  const link=node('span','ch-enter',overview?'':primary);
  link.append(mark('right'));
  lead.append(art,title,link);
  const items=node('div','ch-actions');
  for(const action of overview?short:tools){
   const [label,symbol,open,hint]=launches[action];
   const b=button('',label,open);
   b.className='ch-starter';
   b.dataset.launch=action;
   const text=node('span','ch-copy');
   text.append(node('span','ch-label',label));
   if(!overview&&hint)text.append(node('span','ch-hint',hint));
   b.append(mark(symbol),text);
   if(!overview)b.append(mark('right'));
   items.append(b);
  }
  panel.append(lead,items);
  return panel;
 }
 function renderChatHome(){
  const host=$('chatHomeHeader');
  if(!host)return;
  const top=node('div','ch-context-row');
  const activeProd=(harnessClient.state.productions||[]).find(p=>p.id===harnessClient.state.activeProductionId)?.title
   ||(typeof projectDesk!=='undefined'?projectDesk.summary?.()?.title:null)
   ||'Untitled production';
  const ws=harnessClient.state.workspaces.find(w=>w.id===harnessClient.state.activeWorkspaceId);
  for(const [view,icon,name,label] of [
   ['productions','clapper',activeProd,'Switch or create production'],
   ['workspaces','workspace',ws?.name||'AI workspace','Choose AI workspace'],
  ]){
   const b=button('',label+': '+name,()=>setView(view));
   b.className='ch-pill';
   b.title=name;
   b.append(mark(icon),node('span','',name),mark('down'));
   top.append(b);
  }

  const film=typeof filmDesk!=='undefined'?filmDesk.current():null;
  if(film){
   const open=button('','Open screenplay '+film.title,()=>filmDesk.open());
   open.className='ch-pill ch-attached';
   open.append(mark('script'),node('span','',film.title));
   top.append(open);
  }
  const attached=harnessClient.state.workflows.find(w=>w.id===harnessClient.state.activeWorkflowId);
  if(attached){
   const remove=button('','Remove '+attached.name+' from chat',()=>harnessClient.setActiveWorkflow(null));
   remove.className='ch-pill ch-attached';
   remove.append(mark('model'),node('span','',attached.name),mark('close'));
   top.append(remove);
  }
  const mode=harnessClient.state.homeMode;
  const all=mode==='all';
  $('studioTools').title=all?'Studio tools':workflows[mode].label+' tools and other studios';
  host.dataset.mode=mode;
  for(const b of document.querySelectorAll('.ch-modes button')){
   b.setAttribute('aria-pressed',String(b.dataset.mode===mode));
  }
  // Leave the controls (and keyboard focus) intact on unrelated refreshes.
  const browse=document.querySelector('#aiPanel .ch-browse');
  if(browse&&browse.dataset.mode!==mode){
   const layout=node('div','ch-layout');
   for(const key of all?Object.keys(workflows):[mode])layout.append(workflowPanel(key,all));
   browse.dataset.mode=mode;
   browse.querySelector('.ch-strip').replaceChildren(layout);
  }
  const content=node('div','ch-body');
  content.append(top);
  const recent=harnessClient.state.artifacts.slice(0,4);
  if(recent.length){
   const strip=node('div','ch-recent');
   strip.append(node('span','ch-recent-label','Recent'));
   for(const a of recent){
    const kind=harnessClient.kindMeta(a.kind).label;
    const chip=button('','Open '+a.title,()=>harnessArtifacts.openArtifact(a.id));
    chip.className='ch-recent-chip';
    chip.title=a.title+' · '+kind;
    chip.append(node('span','',a.title),node('small','',kind));
    strip.append(chip);
   }
   content.append(strip);
  }
  const focused=host.contains(document.activeElement)?document.activeElement:null;
  const index=focused?[...host.querySelectorAll('button')].indexOf(focused):-1;
  const headline=node('h1','ch-title','What are we making?');
  host.replaceChildren(headline,content);
  if(index>=0)host.querySelectorAll('button')[index]?.focus({preventScroll:true});
 }

 // Invalidate outstanding navigation when an editor or a different page opens.
 let hubRequest=0;
 async function renderHub(view){
  const hub=hubEl();
  if(!hub||harnessClient.state.activeView!==view)return;
  const ticket=++hubRequest;
  const current=()=>ticket===hubRequest&&harnessClient.state.activeView===view;
  const pages={
   activity:[renderActivity,()=>harnessClient.refreshActivity(actFilter)],
   productions:[renderProductions,harnessClient.refreshProductions],
   library:[renderLibrary,()=>harnessClient.refreshLibrary(libFilter)],
   team:[renderTeam],
   automations:[renderAutomations,harnessClient.refreshWorkflows],
   workspaces:[renderWorkspaces,harnessClient.refreshWorkspaces],
   connections:[renderConnections,harnessClient.refreshCapabilities],
  };
  const [render,refresh]=pages[view];
  const swap=hub.dataset.page!==view;
  if(swap){
   hub.dataset.page=view;
   const status=node('div','hh-status','Opening '+view+'…');
   status.setAttribute('role','status');
   hub.replaceChildren(status);
  }
  hub.setAttribute('aria-busy','true');
  try{
   if(refresh)await refresh();
   if(current())await render(hub);
  }catch(error){
   if(!current())return;
   const retry=node('div','hh-status');
   retry.setAttribute('role','alert');
   retry.append(node('strong','','Couldn’t open '+view),node('p','muted',error.message),
    button('Try again','Retry '+view,()=>renderHub(view)));
   hub.replaceChildren(retry);
  }finally{
   if(current())hub.removeAttribute('aria-busy');
  }
 }

 function hubHeader(title,subtitle,actions=[]){
  const h=node('header','hh-head');
  const t=node('div','hh-title');
  t.append(node('h1','',title));
  if(subtitle)t.append(node('p','muted',subtitle));
  const act=node('div','hh-actions');
  for(const b of actions)act.append(b);
  h.append(t,act);
  return h;
 }

 // ── Activity Hub ─────────────────────────────────────────────────────────
 function renderActivity(hub){
  const wrap=node('div','hh-page hh-activity');
  const refresh=withMark(button('Refresh','Refresh activity',()=>renderHub('activity')),'refresh');
  const actions=[refresh];
  if(harnessClient.state.activity?.length)actions.unshift(withMark(button('Back to chat','Return to conversation',()=>setView('chat')),'chat'));
  wrap.append(hubHeader('Activity','Changes to productions, workspace notes and tools.',actions));
  const chips=node('div','hh-chips');
  chips.setAttribute('role','group');
  chips.setAttribute('aria-label','Filter activity');
  for(const [c,label] of Object.entries({all:'All',artifact:'Edits',workspace:'Workspaces',memory:'Memory',production:'Productions',system:'System'})){
   const b=button(label,'Filter '+c,async()=>{
    actFilter=c;
    await renderHub('activity');
    if(hub.dataset.page==='activity')hub.querySelector('.hh-chip[aria-pressed=true]')?.focus({preventScroll:true});
   },actFilter===c);
   b.className='hh-chip';chips.append(b);
  }
  const list=node('div','hh-events');
  let day='';
  for(const ev of harnessClient.state.activity||[]){
   const date=new Date(ev.timestamp);
   const valid=Number.isFinite(+date);
   const group=valid?date.toDateString():'Earlier';
   if(group!==day){
    day=group;
    list.append(node('h2','hh-date',day===new Date().toDateString()?'Today':day));
   }
   const row=node('div','hh-row');
   const body=node('div','hh-row-main');
   const time=node('time','mono',valid?date.toLocaleTimeString([],{hour:'2-digit',minute:'2-digit'}):'—');
   if(valid)time.dateTime=date.toISOString();
   const icon={artifact:'edit',production:'clapper',workspace:'workspace',memory:'memory',system:'system'}[ev.category];
   body.append(node('strong','',ev.summary),node('small','muted',ev.category));
   row.append(time,mark(icon||'clock'),body);
   if(ev.artifact_id)row.append(button('Open','Open artifact',()=>harnessArtifacts.openArtifact(ev.artifact_id)));
   list.append(row);
  }
  if(!list.childElementCount){
   const filtered=actFilter!=='all';
   const action=filtered?button('Show all','Show all activity',()=>{actFilter='all';return renderHub('activity');})
    :button('Back to chat','Return to conversation',()=>setView('chat'));
   list.append(startPanel('activity',filtered?'No matching events':'Your production history starts here',
    filtered?'Try another category or show all activity.':'Your first edit, production or saved note will appear on this timeline.',action));
  }
  wrap.append(chips,list);
  hub.replaceChildren(wrap);
 }

 // ── Productions Hub ──────────────────────────────────────────────────────
 function openNewProductionModal(){
  const wrap=node('div','simple-form');
  const mode=harnessClient.state.homeMode;
  const titleIn=node('input');titleIn.placeholder=({stream:'Friday live show',animate:'Flight study',film:'Ridge Walk'})[mode]||'Production name';titleIn.maxLength=120;
  const kindSel=node('select');
  for(const [k,label] of harnessClient.PRODUCTION_KINDS){
   const opt=node('option','',label);opt.value=k;opt.selected=k===workflows[mode]?.kind;kindSel.append(opt);
  }
  const wsSel=node('select');
  const noneOpt=node('option','','No linked workspace');noneOpt.value='';wsSel.append(noneOpt);
  for(const w of harnessClient.state.workspaces){
   const opt=node('option','',w.name);opt.value=w.id;
   if(w.id===harnessClient.state.activeWorkspaceId)opt.selected=true;
   wsSel.append(opt);
  }
  const create=button('Create production','Create production',guarded(async()=>{
   const title=titleIn.value.trim()||'Untitled production';
   const kind=kindSel.value,workspace_id=wsSel.value||null;
   if(typeof projectDesk!=='undefined'&&projectDesk.available?.()){
    if(projectDesk.switching?.())throw Error('Finish switching projects before creating a new production.');
    const doc=await projectDesk.open(null,null,title,false,{kind,workspace_id});
    if(!doc?.id)throw Error('Could not create the new production right now. Try again.');
    const prodId=doc.id;
    if(workspace_id)await harnessClient.call('workspaces','link_production',{id:workspace_id,production_id:prodId});
    await harnessClient.call('activity','record',{category:'production',summary:`Created ${harnessClient.productionLabel(kind)} “${title}”`,production_id:prodId,workspace_id});
   }else{
    const id=crypto.randomUUID();
    harnessClient.state.productions=[{id,title,kind,workspace_id,scenes:state.studio?.scenes?.length||0,updated:new Date().toISOString()},...(harnessClient.state.productions||[])];
    harnessClient.state.activeProductionId=id;
    await harnessClient.call('activity','record',{category:'production',summary:`Created ${harnessClient.productionLabel(kind)} “${title}”`,workspace_id});
   }
   await harnessClient.refreshProductions();
   closeModal();toast('Created production “'+title+'”');
   renderProductions(hubEl());
  }));
  create.className='commit';
  wrap.append(roomTools.field('Title',titleIn),roomTools.field('Type',kindSel),roomTools.field('Workspace',wsSel),create);
  modal('New production',wrap,{width:400});
  titleIn.focus();
 }

 function renderProductions(hub){
  const wrap=node('div','hh-page');
  const newBtn=withMark(button('New production','Create a new production',openNewProductionModal),'plus');
  newBtn.className='commit';
  const mode=harnessClient.state.homeMode;
  const profile=workflows[mode];
  const headerTools=profile?[profile.main,profile.short[0]]:['film','live','motion'];
  const quick=headerTools.map(key=>{
   const [text,icon,run,tip]=launches[key];
   const btn=withMark(button(text,text,run),icon);
   btn.title=tip||text;
   return btn;
  });
  wrap.append(hubHeader('Productions','Scenes, timelines and deliverables for each project.',[newBtn,...quick]));
  const grid=node('div','hh-productions');
  const prods=harnessClient.state.productions||[];
  for(const p of prods){
   const card=node('article','hh-production');
   const current=p.id===harnessClient.state.activeProductionId;
   const badges=node('div','hh-badges');
   badges.append(node('span','hh-kind',harnessClient.productionLabel(p.kind)));
   if(current)badges.append(node('span','hh-open','Current'));
   if(p.workspace_id){
    const ws=harnessClient.state.workspaces.find(w=>w.id===p.workspace_id);
    if(ws)badges.append(node('span','hh-badge subtle',ws.name));
   }
   const acts=node('div','hh-card-actions');
   const stream=p.kind==='livestream';
   const drawn=['animated_film','illustration_collection','game_cinematic'].includes(p.kind);
   const keys=stream?['live','audio']:drawn?['motion','board']:['film','clip'];
   async function enter(run){
    if(projectDesk.available?.()){
     await projectDesk.open(p.id);
     if(projectDesk.summary?.()?.id!==p.id)return;
    }
    harnessClient.state.activeProductionId=p.id;
    return run();
   }
   acts.append(button('Open','Open '+p.title,()=>enter(home)));
   for(const key of keys){
    const [text,,run]=launches[key];
    acts.append(button(text,text,()=>enter(run)));
   }
   const info=node('div','hh-project-info');
   const count=p.scenes||0;
   const updated=harnessClient.relativeTime(p.updated);
   info.append(badges,node('h2','',p.title),node('p','muted',count+(count===1?' scene':' scenes')+(updated?' · '+updated:'')));
   const cover=stream?'stream':drawn?'animate':({documentary:'coast',podcast:'desk',educational:'desk'})[p.kind]||'cinema';
   card.append(still(cover),info,acts);
   grid.append(card);
  }
  if(!prods.length){
   const create=withMark(button('Create production','Create first production',openNewProductionModal),'plus');
   create.className='commit';
   newBtn.remove();
   const [still,title,description]=({
    stream:['stream','Set up your first show','Bring scenes, camera angles and audio together in one production.'],
    animate:['animate','Start your first animation','Keep characters, storyboards and shots together in one production.'],
   })[mode]||['cinema','Start your first production','Choose a format and give it a name. Keep scenes, edits and versions together as you work.'];
   grid.append(startPanel(still,title,description,create));
  }
  wrap.append(grid);
  hub.replaceChildren(wrap);
 }

 // ── Universal Library Hub ────────────────────────────────────────────────
 async function renderLibrary(hub){
  const wrap=node('div','hh-page hh-library');
  const scanBtn=button('Scan library','Scan library folders',guarded(async()=>{
   scanBtn.disabled=true;
   scanBtn.textContent='Scanning…';
   try{
    const res=await harnessClient.call('library','scan',{});
    toast(`Scanned: ${res.added} added, ${res.updated} updated, ${res.skipped} unchanged`);
    if(wrap.isConnected)await reload();
   }finally{
    scanBtn.disabled=false;
    scanBtn.replaceChildren(mark('refresh'),'Scan library');
   }
  }));
  const dupeBtn=button('Find duplicates','Check duplicate media',guarded(async()=>{
   libFilter.dupes=!libFilter.dupes;
   dupeBtn.setAttribute('aria-pressed',String(libFilter.dupes));
   await paintResults();
  }),libFilter.dupes);
  const importBtn=button('Import media','Import media into timeline',()=>chooseMedia('producerFile','edit'));
  importBtn.className='commit';
  wrap.append(hubHeader('Library','Find recordings, artwork and renders on this computer.',[
   withMark(scanBtn,'refresh'),dupeBtn,withMark(importBtn,'plus')
  ]));
  const controls=node('div','hh-toolbar');
  const search=node('input','hh-search');search.type='search';search.placeholder='Search files, tags and transcripts';search.value=libFilter.query;
  search.setAttribute('aria-label','Search library');
  let searchTimer=0;
  search.oninput=()=>{
   libFilter.query=search.value;
   clearTimeout(searchTimer);
   searchTimer=setTimeout(guarded(reload),80);
  };
  const prov=node('select','hh-select');
  prov.setAttribute('aria-label','Filter by provenance');
  for(const [v,l] of [['all','All provenance'],['real','Real footage'],['synthetic','Synthetic'],['altered','Altered']]){
   const o=node('option','',l);o.value=v;if(libFilter.provenance===v)o.selected=true;prov.append(o);
  }
  prov.onchange=guarded(()=>{libFilter.provenance=prov.value;return reload();});
  const find=node('div','hh-find');
  find.append(mark('search'),search);
  controls.append(find,prov);
  const chips=node('div','hh-chips');
  const results=node('div','hh-lib-results');
  chips.setAttribute('role','group');
  chips.setAttribute('aria-label','Media type');
  const status=node('span','sr-only');
  status.setAttribute('role','status');
  wrap.append(controls,chips,status,results);
  hub.replaceChildren(wrap);

  let paintId=0;
  async function reload(){
   clearTimeout(searchTimer);
   if(!wrap.isConnected)return;
   const id=++paintId;
   results.setAttribute('aria-busy','true');
   try{
    await harnessClient.refreshLibrary(libFilter);
    if(wrap.isConnected&&id===paintId)await paintResults();
   }catch(e){
    if(id===paintId)results.replaceChildren(node('p','muted',e.message), button('Try again','Retry library search',reload));
   }finally{
    if(id===paintId)results.removeAttribute('aria-busy');
   }
  }
  function paintChips(){
   chips.replaceChildren();
   const kinds={all:'All',footage:'Footage',audio:'Audio',image:'Images',illustration:'Illustrations',vector:'Vectors',
    model_3d:'3D',script:'Scripts',storyboard:'Boards',lut:'LUTs',render:'Renders'};
   for(const [k,label] of Object.entries(kinds)){
    const count=k==='all'?harnessClient.state.library.total:harnessClient.state.library.counts?.[k]||0;
    const b=button(label,'Filter '+k,async()=>{
     libFilter.kind=k;libFilter.dupes=false;dupeBtn.setAttribute('aria-pressed','false');
     await reload();
     chips.querySelector('[aria-pressed=true]')?.focus({preventScroll:true});
    },libFilter.kind===k&&!libFilter.dupes);
    if(count)b.append(node('span','hh-count',String(count)));
    b.className='hh-chip';chips.append(b);
   }
  }
  async function paintResults(){
   results.removeAttribute('aria-busy');
   paintChips();
   if(libFilter.dupes){
    const d=await harnessClient.call('library','duplicates',{});
    if(!libFilter.dupes||!wrap.isConnected)return;
    const list=node('div','hh-list');
    for(const g of d.groups||[]){
     const row=node('div','hh-row');
     row.append(node('strong','',g.count+' identical files'),node('small','mono muted',g.sha256.slice(0,16)+'… — '+g.assets.map(a=>a.name).join(', ')));
     list.append(row);
    }
    if(!(d.groups||[]).length)list.append(node('div','hh-empty','No duplicate files found in the indexed library.'));
    results.replaceChildren(list);
    return;
   }
   const assets=harnessClient.state.library.assets||[];
   const body=node('div','hh-split-body');
   const grid=node('div','hh-asset-grid');
   status.textContent=assets.length+(assets.length===1?' file':' files');
   const icons={footage:'film',audio:'audio',image:'image',illustration:'edit',vector:'edit',model_3d:'model',script:'script',storyboard:'image',lut:'color',render:'render'};
   function select(id,source){
    selectedAssetId=id;
    paintResults();
    const target=assets.findIndex(a=>a.id===source);
    const next=results.querySelectorAll('.hh-asset-card')[target];
    next?.focus({preventScroll:true});
    next?.scrollIntoView({block:'nearest'});
   }
   for(const a of assets){
    const selected=a.id===selectedAssetId;
    const card=button('',a.name,()=>select(selected?null:a.id,a.id),selected);
    card.className='hh-asset-card'+(selected?' selected':'');
    card.draggable=true;
    card.addEventListener('dragstart',()=>{harnessClient.state.dragAsset=a;});
    card.addEventListener('dragend',()=>{harnessClient.state.dragAsset=null;});
    const type=node('span','hh-file-mark');
    type.dataset.kind=a.kind;
    type.append(mark(icons[a.kind]||'folder'));
    const info=node('span','hh-file-info');
    const kindLabel=String(a.kind||'').replace(/_/g,' ');
    info.append(node('strong','',a.name),node('small','muted',kindLabel+' · '+harnessClient.formatBytes(a.size_bytes)));
    card.title=a.rel_ref;
    card.append(type,info,node('span','hh-provenance',a.provenance||'real'));
    grid.append(card);
   }
   if(!assets.length){
    const filtered=libFilter.kind!=='all'||libFilter.provenance!=='all'||libFilter.query;
    const reset=button('Clear filters','Clear library filters',async()=>{
     libFilter={query:'',kind:'all',provenance:'all',dupes:false};
     search.value='';prov.value='all';
     await reload();
     search.focus();
    });
    grid.append(filtered?startPanel('archive','No matching files','Try a shorter search or clear the filters.',reset):
     startPanel('archive','Bring your media into view','Scan your library to find recordings, renders and graphics. Originals stay where they are.',button('Browse files','Choose a file to edit',()=>chooseMedia('producerFile','edit'))));
   }
   body.append(grid);
   const sel=assets.find(a=>a.id===selectedAssetId);
   if(sel){
    const insp=node('aside','hh-inspector');
    insp.setAttribute('aria-label','File details');
    const close=withMark(button('','Close file details',()=>select(null,sel.id)),'close');
    close.className='hh-inspector-close';
    insp.append(close);
    insp.append(
     node('h3','',sel.name),
     node('p','mono muted',String(sel.kind||'').replace(/_/g,' ')+' · '+harnessClient.formatBytes(sel.size_bytes)),
     node('div','hh-kv','Path ref: '+sel.rel_ref),
     node('div','hh-kv','Provenance: '+sel.provenance),
     node('div','hh-kv','Rights: '+sel.rights),
     node('div','hh-kv mono','SHA-256: '+(sel.sha256?sel.sha256.slice(0,20)+'…':'—'))
    );
    const acts=node('div','hh-card-actions');
    acts.append(
     button('Open timeline','Open timeline',()=>harnessArtifacts.openKind('video_timeline')),
     button('New illustration','Start an illustration named after this file',()=>harnessArtifacts.createAndOpen('vector_illustration',{title:sel.name+' Layout'}))
    );
    insp.append(acts);
    body.append(insp);
   }
   results.replaceChildren(body);
  }
  await paintResults();
 }

 // ── Team Hub (bridges crewDesk) ──────────────────────────────────────────
 function renderTeam(hub){
  const wrap=node('div','hh-page hh-team');
  const invite=button('Start or join session','Launch collaboration session',()=>crewDesk.open());
  invite.className='commit';
  wrap.append(hubHeader('Team','Invite people to work on this production.',[invite]));
  const layout=node('div','hh-crew');
  const intro=node('div','hh-crew-intro');
  intro.append(still('crew'),node('h2','','One production, different roles'),
   node('p','muted','The host chooses what each guest can change when they join.'));
  const roles=node('dl','hh-roles');
  for(const [icon,title,detail] of [
   ['chat','Comment','Leave feedback without changing the scene.'],
   ['workspace','Arrange layers','Position elements in a scene.'],
   ['signal','Switch scenes','Choose which scene goes to Program.'],
   ['sliders','Arrange and switch','Adjust the layout and switch the live picture.'],
  ]){
   const name=node('dt','',title);
   name.prepend(mark(icon));
   roles.append(name,node('dd','muted',detail));
  }
  layout.append(intro,roles);
  wrap.append(layout);
  hub.replaceChildren(wrap);
 }

 // Links take the operator to the relevant tool. Nothing runs on navigation.
 function renderAutomations(hub){
  const wrap=node('div','hh-page hh-automations');
  const newAi=withMark(button('New AI workflow','Create new AI workflow',()=>workflowStudio.openNewWorkflowModal()),'plus');
  newAi.className='commit';
  const create=withMark(button('New macro','Create legacy workflow macro',()=>{showRoom('plugins');$('createPlugin')?.click();}),'plus');
  wrap.append(hubHeader('Automations','Choose a workflow to edit its stages, tools and review steps.',[newAi]));
  const wfHost=node('div','ws-hub-host');
  if(typeof workflowStudio!=='undefined')workflowStudio.mountHubSection(wfHost);
  wrap.append(wfHost);
  const legacy=node('div','hh-actions');
  legacy.append(button('Workflow library','Open plugins view',()=>showRoom('plugins')),create);
  wrap.append(legacy);
  const tools=[
   ['Editing','cut','Find cuts','Locate hard cuts, dissolves and fades.'],
   ['Editing','mic','Transcribe words','Turn speech into a timecoded transcript.'],
   ['Editing','audio','Tighten pauses','Review quiet sections before cutting.'],
   ['Editing','clock','Find beats','Mark beats and downbeats on a timeline.'],
   ['Finishing','color','Auto color','Measure exposure and white balance.'],
   ['Finishing','monitor','Live video scopes','Inspect levels, color and distribution.','video_scopes'],
   ['Delivery','film','Check file','Look for black frames, silence and frozen video.'],
   ['Delivery','render','Make versions','Prepare vertical, square, audio and master copies.'],
  ];
  const list=node('div','hh-tools');
  let group='';
  for(const [section,key,title,desc,kind='video_timeline'] of tools){
   if(group!==section){group=section;list.append(node('h2','',section));}
   const label=kind==='video_scopes'?'Open scopes':'Open timeline';
   const row=button('',label+' for '+title,()=>harnessArtifacts.openKind(kind));
   row.className='hh-tool';
   row.append(mark(key),node('strong','',title),node('span','muted',desc),node('span','hh-link',label),mark('right'));
   list.append(row);
  }
  wrap.append(list);
  hub.replaceChildren(wrap);
 }

 // ── Workspaces Hub (persistent AI context, distinct from Productions) ────
 function openNewWorkspaceModal(){
  const wrap=node('div','simple-form');
  const nameIn=node('input');nameIn.placeholder='e.g. Documentary House Style';nameIn.maxLength=80;
  const instIn=node('textarea');instIn.rows=4;instIn.placeholder='Persistent creative instructions across linked productions…';
  const create=button('Create workspace','Create workspace',guarded(async()=>{
   const name=nameIn.value.trim();if(!name)return nameIn.focus();
   const res=await harnessClient.call('workspaces','create',{name,instructions:instIn.value});
   harnessClient.setActiveWorkspace(res.workspace.id);
   selectedWsId=res.workspace.id;
   await harnessClient.refreshWorkspaces();
   closeModal();toast('Created workspace “'+name+'”');
   renderWorkspaces(hubEl());
  }));
  create.className='commit';
  wrap.append(roomTools.field('Name',nameIn),roomTools.field('Instructions',instIn),create);
  modal('New AI workspace',wrap,{width:440});
  nameIn.focus();
 }

 async function renderWorkspaces(hub){
  const wrap=node('div','hh-page');
  const newBtn=withMark(button('New workspace','Create AI workspace',openNewWorkspaceModal),'plus');
  newBtn.className='commit';
  wrap.classList.add('hh-workspaces');
  wrap.append(hubHeader('Workspaces','Set the instructions and approved notes Producer uses across projects.',[newBtn]));
  const list=harnessClient.state.workspaces||[];
  if(!list.some(w=>w.id===selectedWsId))selectedWsId=harnessClient.state.activeWorkspaceId||list[0]?.id||null;
  if(!list.length){
   wrap.append(startPanel('desk','Give each project its own brief','Keep a house style for a series or a separate brief for a client. Only notes you approve go into chat.',newBtn));
   hub.replaceChildren(wrap);
   return;
  }
  const requested=selectedWsId;
  const ticket=hubRequest;
  const body=node('div','hh-split-body');
  const col=node('div','hh-list');
  for(const w of list){
   const row=node('button','hh-ws-item'+(w.id===selectedWsId?' selected':''));
   row.type='button';
   row.setAttribute('aria-pressed',String(w.id===selectedWsId));
   row.append(
    node('strong','',w.name),
    node('small','muted',`${w.memory_approved} approved · ${w.memory_draft} draft · ${w.linked_productions.length} productions`)
   );
   row.onclick=guarded(async()=>{
    selectedWsId=w.id;await renderWorkspaces(hub);
    hub.querySelector('.hh-ws-item.selected')?.focus({preventScroll:true});
   });
   col.append(row);
  }
  body.append(col);

  if(selectedWsId){
   try{
    const res=await harnessClient.call('workspaces','get',{id:selectedWsId});
    if(ticket!==hubRequest||requested!==selectedWsId||harnessClient.state.activeView!=='workspaces')return;
    const ws=res.workspace;
    const detail=node('section','hh-inspector');
    const isActive=harnessClient.state.activeWorkspaceId===ws.id;
    const useBtn=button(isActive?'Active workspace':'Use in chat','Activate workspace',()=>{
     harnessClient.setActiveWorkspace(ws.id);toast('Active workspace: '+ws.name);renderWorkspaces(hub);
    },isActive);
    const inst=node('textarea','he-script-body');inst.rows=4;inst.value=ws.instructions||'';inst.placeholder='Describe your style, audience or format…';inst.setAttribute('aria-label','Workspace instructions');
    const saveInst=button('Save instructions','Save workspace instructions',guarded(async()=>{
     await harnessClient.call('workspaces','update',{id:ws.id,instructions:inst.value});
     await harnessClient.refreshWorkspaces();toast('Saved workspace instructions');
    }));
    const memWrap=node('div','hh-mem-list');
    for(const m of ws.memory||[]){
     const mr=node('div','hh-mem-row');
     mr.append(
      node('span','hh-badge '+m.approval,m.approval),
      node('span','hh-mem-text',m.text),
      button('Approve','Approve memory',async()=>{
       await harnessClient.call('workspaces','set_memory_approval',{id:ws.id,memory_id:m.id,approval:'approved'});
       await harnessClient.refreshWorkspaces();renderWorkspaces(hub);
      },m.approval==='approved'),
      button('Reject','Reject memory',async()=>{
       await harnessClient.call('workspaces','set_memory_approval',{id:ws.id,memory_id:m.id,approval:'rejected'});
       await harnessClient.refreshWorkspaces();renderWorkspaces(hub);
      },m.approval==='rejected')
     );
     memWrap.append(mr);
    }
    const addMemIn=node('input','hh-search');addMemIn.placeholder='Write a note for review…';addMemIn.setAttribute('aria-label','Draft memory note');
    const addMemBtn=button('Add memory','Add draft memory note',guarded(async()=>{
     if(!addMemIn.value.trim())return;
     await harnessClient.call('workspaces','add_memory',{id:ws.id,kind:'style',text:addMemIn.value.trim(),proposed_by:'user',approved:false});
     await harnessClient.refreshWorkspaces();renderWorkspaces(hub);
    }));
    const addRow=node('div','hh-toolbar');addRow.append(addMemIn,addMemBtn);
    detail.append(
     node('h3','',ws.name),
     useBtn,
     node('div','he-panel-title','Persistent instructions'),
     inst,saveInst,
     node('div','he-panel-title','Memory'),node('p','muted','Only approved notes are included in chat.'),
     memWrap,addRow
    );
    body.append(detail);
   }catch{
    if(ticket!==hubRequest||requested!==selectedWsId||harnessClient.state.activeView!=='workspaces')return;
    const retry=node('div','hh-empty','This workspace could not be loaded. ');
    retry.append(button('Refresh','Refresh workspaces',()=>renderHub('workspaces')));
    body.append(retry);
   }
  }
  wrap.append(body);
  hub.replaceChildren(wrap);
 }

 // ── Connections Hub ──────────────────────────────────────────────────────
 function renderConnections(hub){
  const wrap=node('div','hh-page hh-connections');
  wrap.append(hubHeader('Connections','Choose a source, service or device to configure.'));
  const list=node('div','hh-patchbay');
  const groups=[
   ['Services',[
    ['chat','AI providers & models','Choose an account or a local model.',()=>settingsPage.open('account')],
    ['link','Connected apps','Pair an MCP client and review edit permissions.',()=>{if(typeof studioMcp!=='undefined')studioMcp.open();else settingsPage.open('account');}],
    ['signal','Streaming channels','Set up destinations for your live output.',()=>{if(typeof channelDesk!=='undefined')channelDesk.open();else showRoom('deliver');}],
   ]],
   ['Studio',[
    ['camera','Cameras & microphones','Select capture devices and route audio.',()=>harnessArtifacts.openKind('camera_control')],
    ['light','Studio lighting','Plan lighting or configure a local device.',()=>harnessArtifacts.openKind('lighting_env')],
    ['folder','Processing engine','Choose the folder for external media tools.',()=>settingsPage.open('storage')],
   ]],
  ];
  for(const [name,items] of groups){
   const group=node('section','hh-service-group');
   group.append(node('h2','',name));
   for(const [key,title,desc,run] of items){
    const row=button('','Configure '+title,run);
    row.className='hh-service';
    const body=node('span','hh-row-main');
    body.append(node('strong','',title),node('span','muted',desc));
    row.append(mark(key),body,mark('right'));
    group.append(row);
   }
   list.append(group);
  }
  wrap.append(list);
  const caps=harnessClient.state.capabilities;
  if(caps?.connected_media_tools?.length){
   const info=node('details','hh-runtime');
   const presets=caps.connected_media_tools;
   const names=presets.map(t=>typeof t==='string'?t:t.name||t.crate||t.binary).filter(Boolean);
   info.append(node('summary','',presets.length+' media presets'),
    node('p','muted',[...new Set(names)].join(' · ')));
   wrap.append(info);
  }
  hub.replaceChildren(wrap);
 }

 // ── Persistent Conversation Sync Hook ────────────────────────────────────
 // Match control_server.rs 65,536-byte HTTP JSON body limit with headroom.
 const MAX_STORED_MSG_CHARS=12000;
 const MAX_STORED_MESSAGES=200;
 const GATEWAY_BODY_BUDGET=56000;
 const MAX_SINGLE_MSG_JSON_BYTES=52000;
 const wireEncoder=typeof TextEncoder!=='undefined'?new TextEncoder():null;
 function utf8Bytes(str){return wireEncoder?wireEncoder.encode(String(str)).length:String(str).length*3;}
 function sanitizeWireText(raw){
  let cleaned=String(raw??'').replace(/[\u0000-\u0008\u000b-\u001f\u007f]/g,'').trim();
  if(!cleaned)return '';
  const cps=[...cleaned];
  if(cps.length>MAX_STORED_MSG_CHARS)cleaned=cps.slice(0,MAX_STORED_MSG_CHARS).join('');
  if(utf8Bytes(JSON.stringify(cleaned))>MAX_SINGLE_MSG_JSON_BYTES){
   const arr=[...cleaned];
   let lo=0,hi=arr.length,best='';
   while(lo<=hi){
    const mid=(lo+hi)>>1;
    const cand=arr.slice(0,mid).join('');
    if(utf8Bytes(JSON.stringify(cand))<=MAX_SINGLE_MSG_JSON_BYTES){best=cand;lo=mid+1;}
    else hi=mid-1;
   }
   cleaned=best.trim();
  }
  return cleaned;
 }
 const UUID_RE=/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
 function isUuid(v){return typeof v==='string'&&UUID_RE.test(v);}
 function normalizeWireMessage(m){
  if(!m||!['user','assistant','system'].includes(m.role))return null;
  const text=sanitizeWireText(m.text);
  if(!text)return null;
  const message_id=isUuid(m.message_id)?m.message_id:isUuid(m.id)?m.id:crypto.randomUUID();
  const engine=m.role==='user'?'':String(m.engine||'').replace(/[\r\n\t]+/g,' ').trim().slice(0,64);
  return {message_id,role:m.role,text,engine};
 }
 function harnessBodyBytes(action,args){
  return utf8Bytes(JSON.stringify({op:'harness',args:{domain:'conversations',action,args}}));
 }
 function takeMessageChunk(action,baseArgs,queue){
  const chunk=[];
  while(queue.length){
   const next=queue[0];
   const candidate=chunk.concat(next);
   if(harnessBodyBytes(action,{...baseArgs,messages:candidate})<=GATEWAY_BODY_BUDGET){
    chunk.push(queue.shift());
   }else{
    break;
   }
  }
  return chunk;
 }
 function removeCommittedMessages(chat,chunk){
  if(!Array.isArray(chat._inheritedMessages)||!chunk.length)return;
  const sentIds=new Set(chunk.map(m=>m.message_id));
  chat._inheritedMessages=chat._inheritedMessages.filter(m=>!sentIds.has(m.message_id));
  if(!chat._inheritedMessages.length)chat._inheritedMessages=null;
 }
 async function recoverIfTrashed(chat){
  if(!chat?._trashedId)return;
  const id=chat._trashedId;
  await harnessClient.call('conversations','restore',{id});
  chat._persistedId=id;
  chat._storageId=id;
  chat._trashedId=null;
 }
 async function ensurePersisted(chat){
  if(!chat||chat._deleted)return false;
  if(chat._trashedId)await recoverIfTrashed(chat);
  if(!chat._persistedId){
   const id=chat._storageId||crypto.randomUUID();
   chat._storageId=id;
   const pending=Array.isArray(chat._inheritedMessages)?chat._inheritedMessages.slice():[];
   const createBase={
    id,
    title:chat.title||'New chat',
    production_id:harnessClient.state.activeProductionId,
    workspace_id:harnessClient.state.activeWorkspaceId,
   };
   const firstChunk=pending.length?takeMessageChunk('create',createBase,pending):[];
   const created=await harnessClient.call('conversations','create',{
    ...createBase,
    ...(firstChunk.length?{messages:firstChunk}:{}),
   });
   chat._persistedId=id;
   removeCommittedMessages(chat,firstChunk);
   if(chat._pendingTitle&&chat._pendingTitle===created?.conversation?.title)chat._pendingTitle=null;
   if(chat._deleted){deletedChatIds.add(id);return false;}
  }
  while(Array.isArray(chat._inheritedMessages)&&chat._inheritedMessages.length){
   if(chat._deleted){deletedChatIds.add(chat._persistedId);return false;}
   const pending=chat._inheritedMessages.slice();
   const chunk=takeMessageChunk('append_messages',{id:chat._persistedId},pending);
   if(!chunk.length)break;
   await harnessClient.call('conversations','append_messages',{
    id:chat._persistedId,
    messages:chunk,
   });
   removeCommittedMessages(chat,chunk);
   if(chat._deleted){deletedChatIds.add(chat._persistedId);return false;}
  }
  if(!chat._deleted&&chat._pendingTitle&&chat._persistedId){
   const pendingTitle=chat._pendingTitle;
   await harnessClient.call('conversations','rename',{id:chat._persistedId,title:pendingTitle});
   if(chat._pendingTitle===pendingTitle)chat._pendingTitle=null;
  }
  return !chat._deleted;
 }

 function persistBranch(chat,inherited=[]){
  if(!chat||chat._deleted||!Array.isArray(inherited)||!inherited.length)return;
  const cleaned=inherited.map(normalizeWireMessage).filter(Boolean).slice(-MAX_STORED_MESSAGES);
  if(!cleaned.length)return;
  chat._inheritedMessages=cleaned;
  chat._persistQueue=(chat._persistQueue||Promise.resolve()).then(async()=>{
   const ok=await ensurePersisted(chat);
   if(!ok||chat._deleted)return;
   await harnessClient.refreshConversations().catch(()=>{});
  }).catch(()=>{});
 }

 function renameConversation(chat,title){
  if(!chat||chat._deleted||!title)return;
  chat._pendingTitle=title;
  chat._persistQueue=(chat._persistQueue||Promise.resolve()).then(async()=>{
   if(chat._deleted)return;
   if(chat._trashedId)await recoverIfTrashed(chat);
   if(!chat._persistedId||!chat._pendingTitle)return;
   const pendingTitle=chat._pendingTitle;
   await harnessClient.call('conversations','rename',{id:chat._persistedId,title:pendingTitle});
   if(chat._pendingTitle===pendingTitle)chat._pendingTitle=null;
   await harnessClient.refreshConversations().catch(()=>{});
  }).catch(()=>{});
 }

 function persistMessage(role,text,engine='',artifactId=null){
  const chat=studioChats.active?.();
  if(!chat||chat._deleted)return;
  const cleanText=sanitizeWireText(text);
  if(!cleanText)return;
  const cleanRole=role==='user'?'user':role==='system'?'system':'assistant';
  const cleanEngine=cleanRole==='user'?'':String(engine||'').replace(/[\r\n\t]+/g,' ').trim().slice(0,64);
  const msg={
   message_id:crypto.randomUUID(),
   role:cleanRole,
   text:cleanText,
   engine:cleanEngine,
   ...(artifactId&&isUuid(artifactId)?{artifact_id:artifactId}:{}),
  };
  const queue=Array.isArray(chat._inheritedMessages)?chat._inheritedMessages:[];
  queue.push(msg);
  chat._inheritedMessages=queue.slice(-MAX_STORED_MESSAGES);
  chat._persistQueue=(chat._persistQueue||Promise.resolve()).then(async()=>{
   const ok=await ensurePersisted(chat);
   if(!ok||chat._deleted)return;
   await harnessClient.refreshConversations().catch(()=>{});
  }).catch(()=>{});
 }

 function deleteConversation(chat,onFailed=null){
  if(!chat)return Promise.resolve(null);
  const gen=(chat._lifecycleGen=(chat._lifecycleGen||0)+1);
  chat._deleted=true;
  if(chat._persistedId)deletedChatIds.add(chat._persistedId);
  if(chat._storageId)deletedChatIds.add(chat._storageId);
  const prev=chat._persistQueue||Promise.resolve();
  const op=prev.catch(()=>{}).then(async()=>{
   if(chat._lifecycleGen!==gen||!chat._deleted)return null;
   const id=chat._persistedId||chat._storageId;
   if(!id)return null;
   deletedChatIds.add(id);
   let res;
   try{
    res=await harnessClient.call('conversations','delete',{id});
   }catch(err){
    if(chat._lifecycleGen!==gen){
     chat._trashedId=id;
     return null;
    }
    try{
     await harnessClient.call('conversations','restore',{id});
     chat._persistedId=id;
     chat._storageId=id;
     chat._trashedId=null;
    }catch(recErr){
     chat._trashedId=/no longer be restored/i.test(String(recErr?.message||recErr))?null:id;
    }
    if(chat._lifecycleGen!==gen)return null;
    chat._deleted=false;
    deletedChatIds.delete(id);
    if(typeof onFailed==='function')onFailed(err);
    await harnessClient.refreshConversations().catch(()=>{});
    return null;
   }
   if(res?.trashed)chat._trashedId=id;
   if(chat._lifecycleGen!==gen)return null;
   chat._trashedId=res?.trashed?id:null;
   if(Array.isArray(harnessClient.state.conversations)){
    harnessClient.state.conversations=harnessClient.state.conversations.filter(c=>c.id!==id);
   }
   await harnessClient.refreshConversations().catch(()=>{});
   return chat._trashedId;
  });
  chat._deleteOp=op;
  chat._persistQueue=op.catch(()=>{});
  return op;
 }

 async function restoreFromTrashAtomic(chat,restoreId){
  const pendingMsgs=Array.isArray(chat._inheritedMessages)?chat._inheritedMessages.slice():[];
  const pendingTitle=chat._pendingTitle||null;
  if(!pendingMsgs.length&&!pendingTitle){
   await harnessClient.call('conversations','restore',{id:restoreId});
   return;
  }
  let committed=false;
  while(pendingMsgs.length){
   const chunk=takeMessageChunk('restore',{id:restoreId,commit:false},pendingMsgs);
   if(!chunk.length)break;
   const isLast=!pendingMsgs.length;
   const finalArgs={
    id:restoreId,
    messages:chunk,
    ...(pendingTitle?{title:pendingTitle}:{}),
    commit:true,
   };
   const fitsFinal=isLast&&harnessBodyBytes('restore',finalArgs)<=GATEWAY_BODY_BUDGET;
   if(fitsFinal){
    await harnessClient.call('conversations','restore',finalArgs);
    removeCommittedMessages(chat,chunk);
    if(pendingTitle&&chat._pendingTitle===pendingTitle)chat._pendingTitle=null;
    committed=true;
   }else{
    await harnessClient.call('conversations','restore',{id:restoreId,messages:chunk,commit:false});
    removeCommittedMessages(chat,chunk);
   }
  }
  if(!committed){
   await harnessClient.call('conversations','restore',{
    id:restoreId,
    ...(pendingTitle?{title:pendingTitle}:{}),
    commit:true,
   });
   if(pendingTitle&&chat._pendingTitle===pendingTitle)chat._pendingTitle=null;
  }
 }

 function restoreConversation(chat,onRestored=null){
  if(!chat)return Promise.resolve();
  const gen=(chat._lifecycleGen=(chat._lifecycleGen||0)+1);
  const storageId=chat._storageId;
  chat._deleted=false;
  const prev=chat._persistQueue||Promise.resolve();
  const op=prev.catch(()=>{}).then(async()=>{
   if(chat._lifecycleGen!==gen)return;
   const restoreId=chat._trashedId;
   try{
    if(restoreId){
     await restoreFromTrashAtomic(chat,restoreId);
     if(chat._lifecycleGen!==gen)return;
     chat._persistedId=restoreId;
     chat._storageId=restoreId;
     chat._trashedId=null;
    }
    if(chat._lifecycleGen!==gen)return;
    const hasPending=(Array.isArray(chat._inheritedMessages)&&chat._inheritedMessages.length)||(chat._pendingTitle&&chat._persistedId);
    if(hasPending){
     await ensurePersisted(chat);
    }
   }catch(err){
    if(chat._lifecycleGen!==gen)return;
    const stillVisible=typeof conversations!=='undefined'&&conversations.includes(chat);
    if(!stillVisible){
     chat._deleted=true;
     if(restoreId)deletedChatIds.add(restoreId);
     if(chat._persistedId)deletedChatIds.add(chat._persistedId);
     if(storageId)deletedChatIds.add(storageId);
    }
    throw err;
   }
   if(chat._lifecycleGen!==gen)return;
   chat._deleted=false;
   if(typeof onRestored==='function')onRestored();
   if(restoreId)deletedChatIds.delete(restoreId);
   if(chat._persistedId)deletedChatIds.delete(chat._persistedId);
   if(storageId)deletedChatIds.delete(storageId);
   await harnessClient.refreshConversations().catch(()=>{});
  });
  chat._persistQueue=op.catch(()=>{});
  return op;
 }

 function hydrateConversations(){
  const persisted=harnessClient.state.conversations||[];
  if(!persisted.length||typeof conversations==='undefined'||typeof conversation!=='function')return;
  const known=new Set(conversations.flatMap(c=>[c._persistedId,c._storageId]).filter(Boolean));
  let added=0;
  for(const meta of persisted.slice(0,20)){
   if(known.has(meta.id)||deletedChatIds.has(meta.id))continue;
   const c=conversation();
   c._persistedId=meta.id;
   c.title=meta.title||'Conversation';
   c._preview=meta.preview||'';
   c.hydrated=false;
   conversations.push(c);
   added++;
  }
  if(added&&typeof studioSidebar!=='undefined')studioSidebar.chats();
 }

 function install(){
  if(installed||panels.mode)return;
  installed=true;
  setupModes();
  const shortcuts=node('div');
  shortcuts.id='studioShortcuts';
  shortcuts.setAttribute('role','group');
  shortcuts.hidden=true;
  $('studioNav').after(shortcuts);
  withMark($('studioHome'),'home').onclick=guarded(home);
  withMark($('studioTools'),'grid').onclick=guarded(toolsMenu);
  const bindNav=(id,view)=>{const el=$(id);if(el)el.onclick=guarded(()=>{hideSide();return setView(view);});};
  bindNav('navActivity','activity');
  bindNav('navProductions','productions');
  bindNav('navLibrary','library');
  bindNav('navTeam','team');
  bindNav('navAutomations','automations');
  bindNav('navWorkspaces','workspaces');
  bindNav('navConnections','connections');
  prompterDesk.install(withMark(node('button'),'prompter'));
  bindNav('navPrompter','prompter');
  harnessArtifacts.install();
  harnessClient.on(ev=>{
   if(harnessClient.state.activeView==='chat'&&(ev==='workspaces'||ev==='artifacts'||ev==='workspace'||ev==='workflow'||ev==='workflows'||ev==='ready'))renderChatHome();
   if(ev==='ready'||ev==='conversations')hydrateConversations();
  });
  // Keep global search shortcuts clean on non-hub views.
  if(typeof window!=='undefined')window.addEventListener('keydown',e=>{
   if(!e.defaultPrevented&&e.key==='Escape'&&harnessClient.state.activeView==='artifact'&&harnessClient.state.split){
    if($('modalBackdrop').hidden&&$('askMenu').hidden&&$('contextPop').hidden){
     harnessArtifacts.closeSplit();
    }
   }
  });
  // Boot harness data asynchronously without delaying initial paint.
  harnessClient.boot().then(()=>{
   hydrateConversations();
   if(harnessClient.state.activeView==='chat')renderChatHome();
  }).catch(()=>{});
  setView('chat');
 }

 async function loadConversationMessages(chat){
  if(!chat?._persistedId||chat.hydrated!==false)return;
  chat.hydrated=true;
  try{
   const res=await harnessClient.call('conversations','get',{id:chat._persistedId});
   const msgs=res.conversation?.messages||[];
   if(!msgs.length||typeof chatMessage!=='function')return;
   if(chat===activeChat&&!$('chatThread').childElementCount){
    for(const m of msgs)chatMessage(m.role==='user'?'user':'assistant',m.text||'',m.engine||'');
   }else if(chat!==activeChat&&!chat.messages.childNodes.length){
    const prev=activeChat;
    for(const m of msgs){
     const row=node('div','chat-message '+(m.role==='user'?'user':'assistant'));
     row._entry={role:m.role,text:m.text||''};
     row.append(node('span','chat-role',m.role==='user'?'You':'Producer'),formatReply(m.text||''));
     chat.messages.append(row);
    }
    void prev;
   }
  }catch{chat.hydrated=false;}
 }

 return {install,setView,dockChatForArtifact,renderChatHome,persistBranch,renameConversation,persistMessage,deleteConversation,restoreConversation,renderHub,loadConversationMessages};
})();
