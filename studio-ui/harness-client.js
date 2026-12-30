'use strict';
// Unified Creative Intelligence Harness client & reactive state store.
// Works identically over Tauri IPC (`studio_harness`) and the `--serve-ui`
// loopback gateway (`op: "harness"`). Zero external dependencies.
const harnessClient=(()=>{
 const listeners=new Set();
 const state={
  ready:false,
  homeMode:'all',
  activeView:'chat', // chat | activity | productions | library | team | automations | workspaces | connections | artifact
  activeWorkspaceId:null,
  activeWorkflowId:null,
  activeProductionId:null,
  workspaces:[],
  workflows:[],
  productions:[],
  conversations:[],
  artifacts:[],
  catalog:[],
  arrangements:[],
  library:{assets:[],total:0,counts:{}},
  activity:[],
  capabilities:null,
  activeArtifactId:null,
  secondaryArtifactId:null,
  split:false,
  splitRatio:0.54,
  dragAsset:null,
 };
 const PRODUCTION_KINDS=[
  ['feature_film','Feature film'],
  ['short_film','Short film'],
  ['documentary','Documentary'],
  ['commercial','Commercial'],
  ['animated_film','Animated film'],
  ['illustration_collection','Illustration collection'],
  ['youtube_video','YouTube video'],
  ['livestream','Livestream'],
  ['podcast','Podcast'],
  ['virtual_production','Virtual production'],
  ['game_cinematic','Game cinematic'],
  ['music_video','Music video'],
  ['educational','Educational'],
  ['episodic_series','Episodic series'],
 ];
 const ASSET_KINDS=[
  'all','footage','audio','image','illustration','vector','model_3d','material',
  'texture','character','rig','animation','script','storyboard','lut','effect',
  'font','preset','template','render','stock','licensed'
 ];
 function emit(event,detail){
  for(const fn of listeners){try{fn(event,detail,state);}catch{/* observer errors must not break state updates */}}
 }
 function on(fn){listeners.add(fn);return ()=>listeners.delete(fn);}
 async function call(domain,action,args={}){
  if(native)return native('studio_harness',{domain,action,args});
  return api('harness',{domain,action,args});
 }
 function loadPrefs(){
  try{
   const saved=JSON.parse(localStorage.getItem('producer.harness.v1')||'{}');
   if(['all','stream','animate','film','studio3d'].includes(saved.homeMode))state.homeMode=saved.homeMode;
   if(saved.activeWorkspaceId)state.activeWorkspaceId=saved.activeWorkspaceId;
   if(saved.activeWorkflowId)state.activeWorkflowId=saved.activeWorkflowId;
   if(typeof saved.splitRatio==='number'&&saved.splitRatio>=0.25&&saved.splitRatio<=0.75)state.splitRatio=saved.splitRatio;
  }catch{/* ignore malformed local prefs */}
 }
 function savePrefs(){
  try{
   localStorage.setItem('producer.harness.v1',JSON.stringify({
    activeWorkspaceId:state.activeWorkspaceId,
    activeWorkflowId:state.activeWorkflowId,
    homeMode:state.homeMode,
    splitRatio:state.splitRatio,
   }));
  }catch{/* ignore quota errors */}
 }
 async function refreshCatalog(){
  const res=await call('artifacts','catalog',{});
  state.catalog=res.kinds||[];
  emit('catalog',state.catalog);
  return state.catalog;
 }
 async function refreshWorkspaces(){
  const res=await call('workspaces','list',{});
  state.workspaces=res.workspaces||[];
  if(state.activeWorkspaceId&&!state.workspaces.some(w=>w.id===state.activeWorkspaceId)){
   state.activeWorkspaceId=state.workspaces[0]?.id||null;
   savePrefs();
  }
  emit('workspaces',state.workspaces);
  return state.workspaces;
 }
 async function refreshWorkflows(){
  const res=await call('workflows','list',{});
  state.workflows=res.workflows||[];
  if(state.activeWorkflowId&&!state.workflows.some(w=>w.id===state.activeWorkflowId)){
   state.activeWorkflowId=null;
   savePrefs();
  }
  emit('workflows',state.workflows);
  return state.workflows;
 }
 async function refreshProductions(){
  if(typeof projectDesk==='undefined'||!projectDesk.available?.()){
   // In --serve-ui mode without Tauri project IPC, surface current session title cleanly.
   state.productions=state.productions||[];
   emit('productions',state.productions);
   return state.productions;
  }
  try{
   const res=await native('studio_production',{action:'list',args:{}});
   state.productions=res.projects||[];
   const cur=projectDesk.summary?.()?.id;
   if(cur)state.activeProductionId=cur;
  }catch{/* keep prior list */}
  emit('productions',state.productions);
  return state.productions;
 }
 async function refreshConversations(query=''){
  const res=await call('conversations','list',{query});
  state.conversations=res.conversations||[];
  emit('conversations',state.conversations);
  return state.conversations;
 }
 async function refreshArtifacts(){
  const res=await call('artifacts','list',{});
  state.artifacts=res.artifacts||[];
  emit('artifacts',state.artifacts);
  return state.artifacts;
 }
 async function refreshArrangements(){
  const res=await call('artifacts','list_arrangements',{});
  state.arrangements=res.arrangements||[];
  emit('arrangements',state.arrangements);
  return state.arrangements;
 }
 let libraryRequest=0;
 async function refreshLibrary(filters={}){
  const request=++libraryRequest;
  const res=await call('library','search',filters);
  if(request!==libraryRequest)return state.library;
  state.library=res||{assets:[],total:0,counts:{}};
  emit('library',state.library);
  return state.library;
 }
 let activityRequest=0;
 async function refreshActivity(category='all'){
  const request=++activityRequest;
  const res=await call('activity','list',{category,limit:120});
  if(request!==activityRequest)return state.activity;
  state.activity=res.events||[];
  emit('activity',state.activity);
  return state.activity;
 }
 async function refreshCapabilities(){
  const res=await call('capabilities','summary',{});
  state.capabilities=res;
  emit('capabilities',res);
  return res;
 }
 async function boot(){
  loadPrefs();
  await Promise.allSettled([
   refreshCatalog(),
   refreshWorkspaces(),
   refreshWorkflows(),
   refreshProductions(),
   refreshConversations(),
   refreshArtifacts(),
   refreshArrangements(),
   refreshLibrary(),
   refreshActivity(),
   refreshCapabilities(),
  ]);
  state.ready=true;
  emit('ready',state);
 }
 function setActiveWorkspace(id){
  state.activeWorkspaceId=id||null;
  savePrefs();
  emit('workspace',state.activeWorkspaceId);
 }
 function setActiveWorkflow(id){
  state.activeWorkflowId=id||null;
  savePrefs();
  emit('workflow',state.activeWorkflowId);
 }
 function productionLabel(kind){
  return PRODUCTION_KINDS.find(([k])=>k===kind)?.[1]||'Production';
 }
 function kindMeta(kind){
  return state.catalog.find(k=>k.kind===kind)||{kind,label:kind.replace(/_/g,' '),category:'Artifact',editor:'harness',supports_split:true};
 }
 function relativeTime(iso){
  if(!iso)return '';
  const diff=Math.max(0,(Date.now()-Date.parse(iso))/1000);
  if(diff<60)return 'just now';
  if(diff<3600)return Math.round(diff/60)+'m ago';
  if(diff<86400)return Math.round(diff/3600)+'h ago';
  return new Date(iso).toLocaleDateString(undefined,{month:'short',day:'numeric'});
 }
 function formatBytes(bytes){
  if(!bytes)return '0 B';
  if(bytes<1024)return bytes+' B';
  if(bytes<1048576)return (bytes/1024).toFixed(1)+' KB';
  if(bytes<1073741824)return (bytes/1048576).toFixed(1)+' MB';
  return (bytes/1073741824).toFixed(2)+' GB';
 }
 return {
  state,on,call,boot,savePrefs,
  PRODUCTION_KINDS,ASSET_KINDS,productionLabel,kindMeta,relativeTime,formatBytes,
  setActiveWorkspace,setActiveWorkflow,
  refreshCatalog,refreshWorkspaces,refreshWorkflows,refreshProductions,refreshConversations,
  refreshArtifacts,refreshArrangements,refreshLibrary,refreshActivity,refreshCapabilities,
 };
})();
