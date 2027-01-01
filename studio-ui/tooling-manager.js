'use strict';
// Producer Tooling Setup, click-to-install, click-to-update, and out-of-date
// notification manager.
//
// Security invariant: installs, updates, and live upstream update checks invoke
// Tauri's main-window-only `studio_tooling` command. In browser `--serve-ui`
// mode only read-only status is queried via `harnessClient.call('workflows','tooling')`.
// Zero innerHTML, zero inline handlers, zero secrets or OS paths.
window.toolingManager=(()=>{
 const listeners=new Set();
 const STATUS_LABELS={
  installed:'Up to date',
  outdated:'Update available',
  missing:'Not installed',
  incomplete:'Needs repair',
  bundled:'Bundled',
  installing:'Installing…',
  updating:'Updating…',
 };
 const SOURCE_LABELS={
  producer_managed:'Producer managed',
  system:'System install',
  external_env:'External folder',
  incomplete:'Interrupted install',
  bundled:'Inside Blender',
  none:'Not found',
 };

 let state=null;
 let marker=null;
 let mountedHost=null;
 let pollTimer=0;
 let listenerReady=false;
 let toastShown=false;
 let loading=false;
 let lastError='';

 const el=(tag,cls,text)=>node(tag,cls,text);
 function notify(){
  updateMarker();
  for(const fn of listeners){
   try{fn(state);}catch{/* keep UI resilient */}
  }
  if(mountedHost?.isConnected)renderPanel(mountedHost);
 }
 function on(fn){
  listeners.add(fn);
  return ()=>listeners.delete(fn);
 }
 function tool(id){
  return state?.tools?.find(t=>t.id===id)||null;
 }
 function summary(){
  return state?.summary||{total:0,installed:0,missing:0,outdated:0,core_missing:0,recommended_missing:0,checked_at_ms:0,check_source:'local_only'};
 }
 function activeJob(){
  return state?.active_job||null;
 }
 function isRunning(){
  return activeJob()?.state==='running';
 }
 function formatCheckedAt(ms){
  if(!ms)return 'Not checked yet';
  const diff=Math.max(0,(Date.now()-ms)/1000);
  if(diff<60)return 'Checked just now';
  if(diff<3600)return 'Checked '+Math.round(diff/60)+'m ago';
  if(diff<86400)return 'Checked '+Math.round(diff/3600)+'h ago';
  return 'Checked '+new Date(ms).toLocaleDateString(undefined,{month:'short',day:'numeric'});
 }
 function formatVersionDiff(t){
  if(t.status==='bundled')return t.installed_version?'v'+t.installed_version+' (with Blender)':'Requires Blender';
  if(!t.installed)return t.latest_version?'Target '+formatVer(t.latest_version):'Not installed';
  if(t.update_available&&t.latest_version)return formatVer(t.installed_version)+' → '+formatVer(t.latest_version);
  return t.installed_version?formatVer(t.installed_version):'Installed';
 }
 function formatVer(v){
  if(!v)return '—';
  return /^[0-9]/.test(v)?'v'+v:v;
 }

 async function invokeTooling(action,args={}){
  if(!native)throw new Error('Open the Producer desktop app to install or update tools.');
  return native('studio_tooling',{action,args});
 }

 async function load(opts={}){
  if(loading&&!opts.force)return state;
  loading=true;
  lastError='';
  try{
   if(native){
    state=await invokeTooling(opts.force?'check_updates':'status',{
     check_updates:!!opts.checkUpdates,
     force_check:!!opts.force,
    });
   }else{
    state=await harnessClient.call('workflows','tooling',{});
   }
   maybeNotifyOutdated();
   ensurePoll();
   notify();
   return state;
  }catch(e){
   lastError=String(e?.message||e);
   notify();
   return state;
  }finally{
   loading=false;
  }
 }

 function maybeNotifyOutdated(){
  if(toastShown||!state)return;
  const s=summary();
  if(s.outdated>0){
   toastShown=true;
   toast(s.outdated===1
    ?'1 Producer tool update available — open Tooling & updates.'
    :s.outdated+' Producer tool updates available — open Tooling & updates.');
  }
 }

 function ensurePoll(){
  clearInterval(pollTimer);
  pollTimer=0;
  if(!native||!isRunning())return;
  pollTimer=setInterval(async()=>{
   try{
    const res=await invokeTooling('job_status',{});
    if(state)state.active_job=res.job||null;
    if(!res.job||res.job.state!=='running'){
     clearInterval(pollTimer);
     pollTimer=0;
     await load();
     if(typeof workflowStudio!=='undefined'&&workflowStudio.notifyChanged)workflowStudio.notifyChanged();
    }else{
     notify();
    }
   }catch{
    clearInterval(pollTimer);
    pollTimer=0;
   }
  },350);
 }

 async function listenEvents(){
  if(listenerReady||!native||!window.__TAURI__?.event?.listen)return;
  listenerReady=true;
  try{
   await window.__TAURI__.event.listen('studio-tooling',ev=>{
    const p=ev?.payload;
    if(!p||!state)return;
    if(p.job)state.active_job=p.job;
    if(p.summary)state.summary=p.summary;
    if(Array.isArray(p.tools))state.tools=p.tools;
    if(p.event==='done'){
     clearInterval(pollTimer);
     pollTimer=0;
     if(p.job?.state==='completed'){
      toast(p.job.completed?.length>1
       ?'Updated '+p.job.completed.length+' tools'
       :'Tool ready');
     }else if(p.job?.state==='canceled'){
      toast('Tool installation canceled');
     }else if(p.job?.errors?.length){
      toast(p.job.errors[0]);
     }
     if(typeof workflowStudio!=='undefined'&&workflowStudio.notifyChanged)workflowStudio.notifyChanged();
    }
    notify();
   });
  }catch{
   listenerReady=false;
  }
 }

 function confirmInstall(t,opts={}){
  const action=opts.action||'install';
  const needsLic=!!t.requires_license_ack;
  const needsHw=!t.platform_compatible||!t.hardware_compatible;
  if(!needsLic&&!needsHw){
   return startAction(action,{tool_id:t.id});
  }
  const box=el('div','simple-form tm-modal');
  const warnings=el('div','tm-modal-warnings');
  if(needsLic){
   const block=el('div','tm-warn-block');
   block.append(
    el('strong','','Commercial license review ('+t.license_spdx+')'),
    el('p','',t.license_note)
   );
   warnings.append(block);
  }
  if(needsHw){
   const block=el('div','tm-warn-block');
   block.append(
    el('strong','','Hardware or platform notice'),
    el('p','',t.hardware_note||('Requires '+t.min_vram_gb+' GB VRAM on supported platform.'))
   );
   warnings.append(block);
  }
  const verb=action==='repair'?'Repair':'Install';
  const cancel=button('Cancel','Cancel '+verb.toLowerCase(),closeModal);
  const go=button(verb+' anyway','Confirm and '+verb.toLowerCase()+' '+t.name,guarded(async()=>{
   if(go.disabled)return;
   go.disabled=true;
   closeModal();
   await startAction(action,{
    tool_id:t.id,
    acknowledge_license:needsLic,
    allow_incompatible_hardware:needsHw,
   });
  }));
  go.className='commit';
  const row=el('div','tm-actions-row');
  row.append(cancel,go);
  box.append(warnings,row);
  modal(verb+' '+t.name+'?',box,{width:460});
  cancel.focus();
 }

 function confirmExternalUpdate(t){
  const envLabel=t.external_env_var||'external folder';
  const box=el('div','simple-form tm-modal');
  const warnings=el('div','tm-modal-warnings');
  const block=el('div','tm-warn-block');
  block.append(
   el('strong','','Update externally managed repository?'),
   el('p','',t.name+' points to an external folder configured by '+envLabel+'. Continuing will run git pull --ff-only inside that repository (bulk Update all excludes it).')
  );
  warnings.append(block);
  const cancel=button('Cancel','Cancel external update',closeModal);
  const go=button('Update external','Confirm external update for '+t.name,guarded(async()=>{
   if(go.disabled)return;
   go.disabled=true;
   closeModal();
   await startAction('update',{tool_id:t.id,allow_external_update:true});
  }));
  go.className='commit';
  const row=el('div','tm-actions-row');
  row.append(cancel,go);
  box.append(warnings,row);
  modal('Update '+t.name+'?',box,{width:460});
  cancel.focus();
 }

 async function startAction(action,args={}){
  if(!native){
   toast('Open the Producer desktop app to install or update tools.');
   return null;
  }
  try{
   const res=await invokeTooling(action,args);
   if(res?.job){
    if(!state)state={tools:[],summary:summary(),active_job:res.job};
    else state.active_job=res.job;
    ensurePoll();
    notify();
   }
   if(res?.skipped?.length){
    toast('Skipped '+res.skipped.length+' tool'+(res.skipped.length===1?'':'s')+' needing review.');
   }
   return res;
  }catch(e){
   toast(String(e?.message||e));
   throw e;
  }
 }

 async function cancelActive(){
  if(!native)return;
  try{
   await invokeTooling('cancel',{});
   toast('Canceling…');
  }catch(e){
   toast(String(e?.message||e));
  }
 }

 function ensureMarker(){
  if(marker?.isConnected)return marker;
  const bar=document.querySelector('.statusbar');
  const help=$('helpButton');
  if(!bar||!help)return null;
  marker=button('','Tooling and updates',()=>settingsPage.open('tooling'));
  marker.id='toolingMarker';
  marker.className='tm-marker';
  marker.hidden=true;
  const dot=el('i','tm-marker-dot');
  dot.setAttribute('aria-hidden','true');
  const text=el('span','tm-marker-text','');
  marker.append(dot,text);
  bar.insertBefore(marker,help);
  return marker;
 }

 function updateMarker(){
  const m=ensureMarker();
  if(!m)return;
  const s=summary();
  const job=activeJob();
  m.classList.remove('is-outdated','is-missing','is-running');
  if(job?.state==='running'){
   m.hidden=false;
   m.classList.add('is-running');
   const label=job.current_tool_name||'tools';
   m.querySelector('.tm-marker-text').textContent=(job.mode?.startsWith('update')?'Updating ':'Installing ')+label+' · '+(job.percent||0)+'%';
   m.title='View live tool setup progress';
   m.setAttribute('aria-label',m.querySelector('.tm-marker-text').textContent);
   return;
  }
  if(s.outdated>0){
   m.hidden=false;
   m.classList.add('is-outdated');
   const text=s.outdated===1?'1 tool update':s.outdated+' tool updates';
   m.querySelector('.tm-marker-text').textContent=text;
   m.title='Open Tooling & updates to update outdated tools';
   m.setAttribute('aria-label',text+' available. Open Tooling and updates');
   return;
  }
  if(s.core_missing>0){
   m.hidden=false;
   m.classList.add('is-missing');
   const text='Setup tools · '+s.core_missing;
   m.querySelector('.tm-marker-text').textContent=text;
   m.title='Install missing core Producer tools';
   m.setAttribute('aria-label',s.core_missing+' core Producer tools missing. Open Tooling and updates');
   return;
  }
  m.hidden=true;
 }

 function buildProgressBanner(job){
  const wrap=el('div','tm-progress');
  wrap.setAttribute('role','status');
  const head=el('div','tm-progress-head');
  const left=el('div','tm-progress-copy');
  left.append(
   el('strong','',job.stage||(job.mode==='update_all'?'Updating tools…':'Installing…')),
   el('span','mono tm-muted',String(job.percent||0)+'%')
  );
  const cancel=button('Cancel','Cancel active tool operation',cancelActive);
  cancel.className='set-button quiet';
  head.append(left,cancel);
  const bar=el('div','tm-bar');
  bar.setAttribute('role','progressbar');
  bar.setAttribute('aria-valuemin','0');
  bar.setAttribute('aria-valuemax','100');
  bar.setAttribute('aria-valuenow',String(job.percent||0));
  const fill=el('div','tm-bar-fill');
  fill.style.width=Math.max(2,Math.min(100,job.percent||0))+'%';
  bar.append(fill);
  wrap.append(head,bar);
  return wrap;
 }

 function actionButtons(t,running){
  const wrap=el('div','tm-row-acts');
  const noNativeTitle='Open the Producer desktop app to install or update tools.';
  if(t.status==='installing'||t.status==='updating'){
   const cancel=button('Cancel','Cancel '+t.name,cancelActive);
   cancel.className='set-button quiet';
   wrap.append(cancel);
   return wrap;
  }
  if(t.install_method==='blender_bundled'){
   const note=el('span','tm-bundled-note',t.installed?'With Blender':'Needs Blender');
   wrap.append(note);
   return wrap;
  }
  if(t.update_available&&t.can_update){
   const upd=button('Update','Update '+t.name,()=>startAction('update',{tool_id:t.id}));
   upd.className='set-button set-main';
   upd.disabled=!native||running;
   if(!native)upd.title=noNativeTitle;
   wrap.append(upd);
  }else if(t.source_kind==='external_env'&&t.update_available&&t.can_update_external){
   const ext=button('Update external…','Review and update external '+t.name,()=>confirmExternalUpdate(t));
   ext.className='set-button';
   ext.disabled=!native||running;
   if(!native)ext.title=noNativeTitle;
   wrap.append(ext);
  }else if(t.needs_repair||t.status==='incomplete'){
   const rep=button('Repair','Repair interrupted '+t.name+' install',()=>confirmInstall(t,{action:'repair'}));
   rep.className='set-button set-main';
   rep.disabled=!native||running;
   if(!native)rep.title=noNativeTitle;
   wrap.append(rep);
  }else if(!t.installed&&t.can_install){
   const inst=button('Install','Install '+t.name,()=>confirmInstall(t));
   inst.className='set-button'+(t.required?' set-main':'');
   inst.disabled=!native||running;
   if(!native)inst.title=noNativeTitle;
   wrap.append(inst);
  }
  return wrap;
 }

 function toolRow(t,running){
  const row=el('article','set-row tm-row tm-status-'+t.status);
  row.dataset.toolId=t.id;
  const text=el('div','set-text tm-row-text');
  const titleLine=el('div','tm-row-title');
  titleLine.append(
   el('b','',t.name),
   el('span','tm-pill '+t.status,STATUS_LABELS[t.status]||t.status)
  );
  if(t.required&&!t.installed)titleLine.append(el('span','tm-tag','Required'));
  if(t.commercial_status!=='allowed')titleLine.append(el('span','tm-tag warn','License check'));
  if(!t.platform_compatible||!t.hardware_compatible)titleLine.append(el('span','tm-tag warn','Hardware check'));

  const desc=el('small','tm-row-desc',t.responsibility);
  const meta=el('div','tm-row-meta');
  meta.append(
   el('span','mono tm-ver',formatVersionDiff(t)),
   el('span','tm-sep','·'),
   el('span','',SOURCE_LABELS[t.source_kind]||t.source_kind),
   el('span','tm-sep','·'),
   el('span','',t.license_spdx)
  );
  if(t.min_vram_gb>0){
   meta.append(el('span','tm-sep','·'),el('span','',t.min_vram_gb+' GB VRAM'));
  }
  text.append(titleLine,desc,meta);
  const redundantDiff=t.update_reason&&(t.update_reason.startsWith('Update available (')||t.update_reason.startsWith('Newer commit available ('));
  if(t.update_reason&&!redundantDiff)text.append(el('small','tm-update-note',t.update_reason));
  else if(t.hardware_note)text.append(el('small','tm-warn-note',t.hardware_note));
  else if(t.commercial_status!=='allowed')text.append(el('small','tm-warn-note',t.license_note));
  row.append(text,actionButtons(t,running));
  return row;
 }

 function renderPanel(host){
  const s=summary();
  const job=activeJob();
  const running=job?.state==='running';
  const tools=state?.tools||[];
  const core=tools.filter(t=>t.category==='core');
  const studio3d=tools.filter(t=>t.category==='cinematic_3d');
  const parts=[];

  // Summary card
  const headCard=el('div','set-card tm-summary-card');
  const headRow=el('div','tm-summary-top');
  const copy=el('div','tm-summary-copy');
  const headline=s.outdated>0
   ?s.outdated+(s.outdated===1?' update available':' updates available')
   :s.core_missing>0
    ?s.core_missing+(s.core_missing===1?' core tool missing':' core tools missing')
    :'All installed tools are up to date';
  copy.append(
   el('strong','',state?headline:'Checking local tools…'),
   el('small','tm-muted',state
    ?`${s.installed} of ${s.total} installed · ${s.missing} missing · ${formatCheckedAt(s.checked_at_ms)}${state.offline_mock?' · Offline fixture':''}`
    :'Scanning this computer without changing your setup.')
  );
  const acts=el('div','tm-actions-row');
  const checkBtn=button('Check for updates','Check WinGet, GitHub, and npm for newer tool versions',guarded(async()=>{
   checkBtn.disabled=true;checkBtn.textContent='Checking…';
   try{await load({force:true});}
   finally{if(checkBtn.isConnected){checkBtn.disabled=!native||running;checkBtn.textContent='Check for updates';}}
  }));
  checkBtn.className='set-button quiet';
  checkBtn.disabled=!native||running;
  if(!native)checkBtn.title='Open the Producer desktop app to check upstream releases.';
  acts.append(checkBtn);
  const bulkUpdatable=tools.filter(t=>t.can_update).length;
  if(bulkUpdatable>0){
   const updAll=button('Update all ('+bulkUpdatable+')','Update all Producer-managed and system outdated tools (excludes external folders)',()=>startAction('update_all',{}));
   updAll.className='set-button set-main';
   updAll.disabled=!native||running;
   acts.append(updAll);
  }
  if(s.recommended_missing>0){
   const instAll=button('Install missing ('+s.recommended_missing+')','Install compatible missing tools',()=>startAction('install_missing',{category:'all'}));
   instAll.className='set-button'+(s.outdated===0?' set-main':'');
   instAll.disabled=!native||running;
   acts.append(instAll);
  }
  headRow.append(copy,acts);
  headCard.append(headRow);
  if(lastError){
   const err=el('p','set-bad',lastError);
   err.setAttribute('role','alert');
   headCard.append(err);
  }
  if(!native){
   headCard.append(el('p','tm-readonly-note','Read-only preview. Open the Producer desktop app to install or update tools.'));
  }
  if(running)headCard.append(buildProgressBanner(job));
  else if(job?.state==='failed'&&job.errors?.length){
   const err=el('p','set-bad',job.errors.join(' · '));
   err.setAttribute('role','alert');
   headCard.append(err);
  }
  parts.push(headCard);

  // Core Producer group
  const coreGroup=el('section','set-group tm-group');
  coreGroup.append(
   el('h3','','Core Producer setup'),
   el('p','set-about','Blender, FFmpeg, Python, Git, Node.js, and WSL2 power rendering, encoding, and isolated AI workflows.')
  );
  const coreCard=el('div','set-card tm-list');
  for(const t of core)coreCard.append(toolRow(t,running));
  if(state?.media_tools){
   const mt=state.media_tools;
   const row=el('div','set-row tm-row tm-media-summary');
   const text=el('div','set-text tm-row-text');
   const titleLine=el('div','tm-row-title');
   titleLine.append(
    el('b','','Connected media tools'),
    el('span','tm-pill bundled',mt.connected_executables+' bundled')
   );
   text.append(titleLine,el('small','tm-row-desc',mt.note));
   row.append(text);
   coreCard.append(row);
  }
  coreGroup.append(coreCard);
  parts.push(coreGroup);

  // Local Cinematic 3D Studio group
  const d3Group=el('section','set-group tm-group');
  d3Group.append(
   el('h3','','Local Cinematic 3D Studio'),
   el('p','set-about','Each Python/Git tool installs into its own isolated environment inside Producer storage so existing projects stay untouched. Commercial-license and VRAM warnings require your confirmation.')
  );
  const d3Card=el('div','set-card tm-list');
  for(const t of studio3d)d3Card.append(toolRow(t,running));
  d3Group.append(d3Card);
  parts.push(d3Group);

  host.replaceChildren(...parts);
 }

 async function mount(host){
  mountedHost=host;
  const box=el('div','tm-panel');
  host.replaceChildren(box);
  mountedHost=box;
  renderPanel(box);
  await listenEvents();
  await load();
  return {
   sync(){if(box.isConnected&&!loading)updateMarker();},
   unmount(){if(mountedHost===box)mountedHost=null;},
  };
 }

 async function install(){
  ensureMarker();
  await listenEvents();
  await load({checkUpdates:false});
 }

 return {
  install,
  mount,
  load,
  on,
  tool,
  summary,
  activeJob,
  isRunning,
  startAction,
  confirmInstall,
  cancelActive,
  formatVersionDiff,
  STATUS_LABELS,
 };
})();
