'use strict';
// Editable AI Workflow Studio & Local Cinematic 3D Studio workbench.
// Built strictly with safe DOM helpers (CSP `script-src 'self'`, zero inline
// scripts/handlers/HTML). All workflow edits persist via `studio_harness`
// (`domain: "workflows"`), keeping Producer's local-only, secret-free,
// and human-review invariants intact.
const workflowStudio=(()=>{
 const mountedViews=new Set();
 // Session drafts are keyed by stable workflow and stage IDs. They are never
 // persisted or attached to chat until the operator explicitly saves.
 const drafts=new Map();

 const STATUS_LABELS={
  compatible:'Compatible',
  partial_wsl2:'Partial / WSL2',
  unsupported_platform:'Unsupported OS',
  insufficient_vram:'Needs more VRAM',
  license_warning:'License warning',
  unknown_hardware:'Check hardware',
  disabled:'Disabled',
 };
 const READINESS_LABELS={
  ready:'Ready',
  partial:'Partial compatibility',
  needs_hardware_or_setup:'Setup or hardware check needed',
  license_review_required:'License review required',
 };
 const ANGLES=['front','3/4','side','back','portrait','turntable'];

 function el(tag,cls,text){return node(tag,cls,text);}
 function btn(text,label,fn,pressed){
  const b=button(text,label,fn,pressed);
  return b;
 }
 function field(label,control,hint){
  const wrap=el('label','ws-field');
  const head=el('span','ws-field-label',label);
  wrap.append(head,control);
  if(hint)wrap.append(el('small','ws-hint',hint));
  return wrap;
 }
 function checkbox(label,checked,onChange,hint){
  const wrap=el('label','ws-check');
  const inp=el('input');inp.type='checkbox';inp.checked=!!checked;
  if(onChange)inp.onchange=()=>onChange(inp.checked);
  const copy=el('span','ws-check-copy');
  copy.append(el('strong','',label));
  if(hint)copy.append(el('small','ws-hint',hint));
  wrap.append(inp,copy);
  return {wrap,inp};
 }
 function slugify(raw){
  return String(raw||'').trim().toLowerCase().replace(/[^a-z0-9]+/g,'-').replace(/^-+|-+$/g,'').slice(0,48)||('workflow-'+Date.now());
 }
 function splitLines(raw){
  return String(raw||'').split('\n').map(x=>x.trim()).filter(Boolean);
 }
 function splitCsv(raw){
  return String(raw||'').split(',').map(x=>x.trim()).filter(Boolean);
 }
 function downloadFile(name,content,mime){
  const a=el('a');a.href=URL.createObjectURL(new Blob([content],{type:mime}));a.download=name;
  document.body.append(a);a.click();a.remove();
  setTimeout(()=>URL.revokeObjectURL(a.href),4000);
 }
 function computeLocalWeighted(rubric,scores){
  let sum=0,wt=0;
  for(const d of rubric||[]){
   const v=Number(scores[d.id]);
   if(!Number.isFinite(v))continue;
   const w=Math.max(0.1,Number(d.weight)||1);
   sum+=v*w;wt+=w;
  }
  return wt>0?Math.round((sum/wt)*100)/100:0;
 }
 function notifyChanged(workflowId){
  for(const view of mountedViews){
   if(!workflowId||view.workflowId===workflowId)void view.reload();
  }
 }

 async function open(workflowId='cinematic-3d-studio',opts={}){
  const selectedWorkflowId=workflowId||'cinematic-3d-studio';
  if(typeof harnessClient!=='undefined'&&!harnessClient.state.workflows?.length){
   await harnessClient.refreshWorkflows().catch(()=>{});
  }
  const wfMeta=(harnessClient.state.workflows||[]).find(w=>w.id===selectedWorkflowId);
  const title=wfMeta?.name||'AI Workflow Studio';
  const existing=(harnessClient.state.artifacts||[]).find(a=>a.kind==='ai_workflow');
  if(existing&&!opts.forceNew){
   const doc=await harnessArtifacts.openArtifact(existing.id,opts);
   const view=[...mountedViews].find(v=>v.docId===doc?.id);
   if(view)await view.switchTo(selectedWorkflowId);
   return doc;
  }
  return harnessArtifacts.createAndOpen('ai_workflow',{
   title,
   state:{workflow_id:selectedWorkflowId},
   ...opts,
  });
 }

 function openNewWorkflowModal(onCreated,cloneDefault='cinematic-3d-studio'){
  const wrap=el('div','simple-form ws-modal-form');
  const nameIn=el('input');nameIn.placeholder='e.g. Stylized Feature Hero';nameIn.maxLength=90;
  const cloneSel=el('select');
  cloneSel.append(Object.assign(el('option','','Blank workflow'),{value:''}));
  for(const w of (harnessClient.state.workflows||[])){
   const o=el('option','',w.name+(w.builtin?' (built-in)':''));
   o.value=w.id;if(w.id===cloneDefault)o.selected=true;
   cloneSel.append(o);
  }
  const create=btn('Create workflow','Create AI workflow',guarded(async()=>{
   const name=nameIn.value.trim();
   if(!name)return nameIn.focus();
   const clone_from=cloneSel.value||undefined;
   const res=await harnessClient.call('workflows','create',{
    name,
    id:slugify(name),
    ...(clone_from?{clone_from}:{}),
   });
   await harnessClient.refreshWorkflows();
   closeModal();
   toast('Created AI workflow “'+res.workflow.name+'”');
   if(onCreated)await onCreated(res.workflow);
   else await open(res.workflow.id);
  }));
  create.className='commit';
  wrap.append(field('Workflow name',nameIn),field('Start from',cloneSel),create);
  modal('New AI workflow',wrap,{width:420});
  nameIn.focus();
 }

 async function openExportPromptModal(workflowId){
  const res=await harnessClient.call('workflows','export_prompt',{workflow_id:workflowId});
  const wrap=el('div','simple-form ws-modal-form');
  const area=el('textarea','ws-export-area');area.rows=16;area.readOnly=true;area.value=res.markdown||'';
  area.setAttribute('aria-label','Rendered orchestrator prompt');
  const row=el('div','ws-btn-row');
  const copyBtn=btn('Copy Markdown','Copy prompt markdown',async()=>{
   try{await navigator.clipboard.writeText(area.value);toast('Copied workflow prompt');}
   catch{area.focus();area.select();toast('Select and copy the prompt text.');}
  });
  const dlBtn=btn('Download .md','Download prompt markdown',()=>{
   downloadFile(workflowId+'.md',area.value,'text/markdown;charset=utf-8');
   toast('Downloaded '+workflowId+'.md');
  });
  dlBtn.className='commit';
  row.append(copyBtn,dlBtn);
  wrap.append(el('p','muted','Generated strictly from local workflow data and hardware snapshot. No secrets or OS paths included.'),area,row);
  modal('Export orchestrator prompt',wrap,{width:680});
 }

 function openAddToolModal(wf,saveFn){
  const wrap=el('div','simple-form ws-modal-form');
  const idIn=el('input');idIn.placeholder='e.g. marmoset_baker';
  const nameIn=el('input');nameIn.placeholder='Tool name';
  const respIn=el('input');respIn.placeholder='Responsibility in pipeline';
  const minV=el('input');minV.type='number';minV.min='0';minV.max='128';minV.step='1';minV.value='0';
  const recV=el('input');recV.type='number';recV.min='0';recV.max='128';recV.step='1';recV.value='8';
  const licIn=el('input');licIn.placeholder='Check upstream license';
  const commSel=el('select');
  for(const [v,l] of [['review_required','Review required'],['allowed','Commercial allowed'],['restricted_territorial','Territorial restriction']]){
   commSel.append(Object.assign(el('option','',l),{value:v}));
  }
  const noteIn=el('input');noteIn.placeholder='License or WSL2 compatibility note';
  const add=btn('Add tool','Add software tool',guarded(async()=>{
   const name=nameIn.value.trim();if(!name)return nameIn.focus();
   const nextStack=[...(wf.software_stack||[]),{
    id:slugify(idIn.value||name),
    name,
    responsibility:respIn.value.trim()||'Local production helper',
    required:false,
    enabled:true,
    min_vram_gb:Number(minV.value)||0,
    recommended_vram_gb:Number(recV.value)||0,
    platforms:['windows'],
    isolation:'isolated_python_venv',
    license_spdx:licIn.value.trim()||'review_upstream',
    commercial_status:commSel.value,
    license_note:noteIn.value.trim()||'Verify license before commercial distribution.',
    local_only:true,
    e2e_verified:false,
   }];
   await saveFn({software_stack:nextStack,summary:'Added tool '+name});
   closeModal();
  }));
  add.className='commit';
  wrap.append(
   field('Tool ID',idIn),
   field('Name',nameIn),
   field('Responsibility',respIn),
   field('Min VRAM (GB)',minV),
   field('Recommended VRAM (GB)',recV),
   field('License SPDX',licIn),
   field('Commercial status',commSel),
   field('Notes',noteIn),
   add
  );
  modal('Add software tool',wrap,{width:460});
  nameIn.focus();
 }

 function mountArtifact(host,doc){
  const wrap=el('div','he-shell ws-studio');
  wrap.dataset.kind='ai_workflow';
  let workflowId=doc.state?.workflow_id||'cinematic-3d-studio';
  let wf=null,hw=null,compat=null,disposed=false,request=0,busy=false;
  let stageFilterTab='pipeline',selectedStageId=null,selectedRunId=null;
  const uid='workflow-'+doc.id+'-'+host.id;
  const head=el('header','ws-head');
  const status=el('div','ws-feedback');
  status.setAttribute('role','status');
  status.hidden=true;
  const body=el('div','ws-body');
  body.setAttribute('role','tabpanel');
  body.id=uid+'-panel';
  body.tabIndex=0;
  wrap.append(head,status,body);
  host.replaceChildren(wrap);

  const viewHandle={
   get workflowId(){return workflowId;},
   docId:doc.id,
   reload:()=>load(),
   switchTo,
  };
  mountedViews.add(viewHandle);

  function feedback(message,retry){
   status.hidden=!message;
   status.replaceChildren();
   if(message)status.append(el('span','',message));
   if(retry)status.append(btn('Retry','Retry loading workflow',retry));
  }

  function setBusy(value){
   busy=value;
   if(value){
    ++request;
    body.setAttribute('aria-busy','false');
    wrap.setAttribute('aria-busy','true');
   }else wrap.removeAttribute('aria-busy');
   head.inert=body.inert=value;
  }

  async function switchTo(id){
   if(disposed||busy||id===workflowId)return;
   const next=harnessClient.state.workflows.find(w=>w.id===id);
   if(!next)throw new Error('This workflow is no longer available.');
   setBusy(true);
   const previous={state:doc.state,title:doc.title};
   doc.state={...doc.state,workflow_id:id};
   doc.title=next.name;
   try{
    await harnessEditors.saveArtifact(doc,'Switched workflow');
   }catch(e){
    Object.assign(doc,previous);
    if(!disposed&&wf)paintHeader();
    throw e;
   }finally{setBusy(false);}
   if(disposed)return;
   workflowId=id;
   wf=hw=compat=null;
   selectedStageId=selectedRunId=null;
   stageFilterTab='pipeline';
   head.replaceChildren();
   await load();
   if(typeof studioTabs!=='undefined')studioTabs.sync();
  }

  async function load(refreshHw=false){
   const ticket=++request;
   const id=workflowId;
   const current=()=>!disposed&&ticket===request&&id===workflowId;
   if(!wf)body.replaceChildren(el('p','ws-empty','Opening workflow…'));
   body.setAttribute('aria-busy','true');
   try{
    if(!harnessClient.state.workflows?.length)await harnessClient.refreshWorkflows();
    if(!current())return;
    const res=await harnessClient.call('workflows','get',{workflow_id:id,include_hardware:stageFilterTab==='stack'&&!refreshHw});
    if(!current())return;
    const env=refreshHw?await harnessClient.call('workflows','environment',{workflow_id:id,refresh:true}):res;
    if(!current())return;
    wf=res.workflow;
    hw=env.hardware;compat=env.compatibility;
    if(!wf.stages.some(s=>s.id===selectedStageId))selectedStageId=wf.stages[0]?.id||null;
    if(!wf.runs.some(r=>r.run_id===selectedRunId))selectedRunId=wf.runs[0]?.run_id||null;
    feedback('');
    paint();
    if(refreshHw)toast('Updated hardware snapshot');
   }catch(e){
    if(!current())return;
    if(!wf||!harnessClient.state.workflows.some(w=>w.id===id)){
     wf=null;
     head.replaceChildren();
     const empty=el('div','ws-empty');
     empty.append(btn('All workflows','Back to AI workflows',()=>harnessShell.setView('automations')));
     body.replaceChildren(empty);
    }
    feedback(String(e?.message||e),()=>load(refreshHw));
   }finally{
    if(current())body.setAttribute('aria-busy','false');
   }
  }

  async function mutate(op,args,success,after){
   if(disposed||busy||!wf)return;
   const id=workflowId;
   const focused=wrap.contains(document.activeElement)?document.activeElement:null;
   const label=focused?.getAttribute('aria-label');
   setBusy(true);
   feedback('Saving…');
   try{
    const res=await harnessClient.call('workflows',op,{workflow_id:id,expected_version:wf.version,...args});
    after?.(res);
    if(res.workflow)wf=res.workflow;
    await harnessClient.refreshWorkflows();
    if(!disposed&&workflowId===id)await load();
    toast(success);
    for(const other of mountedViews)if(other!==viewHandle&&other.workflowId===id)void other.reload();
    return res;
   }catch(e){
    if(!disposed)feedback(String(e?.message||e),()=>load());
    throw e;
   }finally{
    setBusy(false);
    if(!disposed&&document.activeElement===document.body){
     if(focused?.isConnected)focused.focus({preventScroll:true});
     else if(label)[...wrap.querySelectorAll('[aria-label]')].find(n=>n.getAttribute('aria-label')===label)?.focus({preventScroll:true});
    }
   }
  }

  function saveWorkflow(patch,summary='Updated workflow',after){
   return mutate('update',{summary,...patch},'Workflow saved',after);
  }

  function confirmChange(title,message,label,run){
   const expectedId=wf.id,expectedVersion=wf.version;
   const box=el('div','simple-form ws-modal-form');
   const cancel=btn('Cancel','Cancel',closeModal);
   const confirm=btn(label,label,async()=>{
    if(confirm.disabled)return;
    if(disposed||busy||wf?.id!==expectedId||wf?.version!==expectedVersion){
     closeModal();
     return toast('The workflow changed. Check the latest version and try again.');
    }
    confirm.disabled=true;
    try{await run();closeModal();}
    finally{confirm.disabled=false;}
   });
   confirm.className='commit';
   const actions=el('div','ws-btn-row');
   actions.append(cancel,confirm);
   box.append(el('p','',message),actions);
   modal(title,box,{width:420});
   cancel.focus();
  }

  function options(){
   const panel=el('div','simple-form ws-modal-form ws-options');
   function option(label,action){
    return btn(label,label,()=>{closeModal();return action();});
   }
   panel.append(
    option('New workflow',()=>openNewWorkflowModal(created=>switchTo(created.id),workflowId)),
    option('Duplicate workflow',duplicate),
    option('Export prompt',()=>openExportPromptModal(wf.id)),
    option('Export workflow JSON',()=>downloadFile(wf.id+'.workflow.json',JSON.stringify(wf,null,2),'application/json')),
   );
   if(wf.builtin){
    panel.append(option('Reset workflow',()=>confirmChange('Reset this workflow?','Restore the original stages, instructions and tools for “'+wf.name+'”.','Reset workflow',()=>mutate('reset_builtin',{},'Workflow reset'))));
   }else{
    panel.append(option('Delete workflow',()=>confirmChange('Delete this workflow?','This removes “'+wf.name+'” and its saved runs. This action cannot be undone.','Delete workflow',async()=>{
     const id=wf.id;
     await harnessClient.call('workflows','delete',{workflow_id:id,expected_version:wf.version});
     drafts.delete(id);
     await harnessClient.refreshWorkflows();
     await switchTo('cinematic-3d-studio');
     toast('Deleted workflow');
    })));
   }
   modal('Workflow options',panel,{width:340});
   panel.querySelector('button').focus();
  }

  async function duplicate(){
   if(busy)return;
   const name=wf.name.slice(0,80)+' Copy';
   setBusy(true);
   let res;
   try{
    res=await harnessClient.call('workflows','create',{name,id:slugify(name).slice(0,35)+'-'+Date.now().toString(36),clone_from:wf.id});
    await harnessClient.refreshWorkflows();
   }finally{setBusy(false);}
   await switchTo(res.workflow.id);
   toast('Duplicated to “'+res.workflow.name+'”');
  }

  function paintHeader(){
   const top=el('div','ws-head-top');
   const identity=el('div','ws-identity');
   const sel=el('select','ws-switcher');
   sel.setAttribute('aria-label','Active AI workflow');
   for(const w of harnessClient.state.workflows){
    const o=el('option','',w.name);
    o.value=w.id;o.selected=w.id===workflowId;
    sel.append(o);
   }
   sel.onchange=guarded(()=>switchTo(sel.value));
   const ver=el('span','he-version mono','v'+wf.version);
   const local=el('span','ws-local','Local only');
   local.title='Paid generation APIs are disabled';
   identity.append(sel,ver,local);
   const acts=el('div','ws-actions');
   const active=harnessClient.state.activeWorkflowId===workflowId;
   const use=btn(active?'In chat':'Use in chat','Use this workflow in chat',()=>{
    harnessClient.setActiveWorkflow(active?null:workflowId);
    paintHeader();
    head.querySelector('.ws-use').focus();
    toast(active?'Removed from chat':'Attached '+wf.name+' to chat');
   },active);
   use.className='ws-use';
   const copy=btn('Duplicate','Duplicate workflow',duplicate);
   copy.className='ws-duplicate';
   const undo=btn('Undo','Undo last workflow change',()=>mutate('undo',{},'Workflow edit undone'));
   undo.disabled=!wf.revision_history?.length;
   const more=btn('•••','Workflow options',options);
   more.className='ws-more';
   more.setAttribute('aria-haspopup','dialog');
   acts.append(use,copy,undo,more);
   top.append(identity,acts);
   const tabs=el('div','ws-tabs');
   tabs.setAttribute('role','tablist');
   tabs.setAttribute('aria-label','Workflow sections');
   for(const [id,label] of [['pipeline','Pipeline'],['stack','Tools'],['runs','Runs'],['rubric','Quality'],['brief','Brief']]){
    const b=btn(label,label,()=>selectTab(id));
    b.id=uid+'-'+id;
    b.setAttribute('role','tab');
    b.setAttribute('aria-controls',body.id);
    b.dataset.tab=id;
    tabs.append(b);
   }
   tabs.onkeydown=e=>{
    const controls=[...tabs.children],i=controls.indexOf(e.target);
    const to={ArrowRight:(i+1)%controls.length,ArrowLeft:(i+controls.length-1)%controls.length,Home:0,End:controls.length-1}[e.key];
    if(i<0||to===undefined)return;
    e.preventDefault();
    controls[to].click();
   };
   head.replaceChildren(top,tabs);
   syncTabs();
  }

  function syncTabs(){
   for(const b of head.querySelectorAll('[role=tab]')){
    const selected=b.dataset.tab===stageFilterTab;
    b.setAttribute('aria-selected',String(selected));
    b.tabIndex=selected?0:-1;
    if(selected)body.setAttribute('aria-labelledby',b.id);
   }
  }

  function selectTab(id){
   if(busy)return;
   if(stageFilterTab==='stack'&&id!=='stack'&&body.getAttribute('aria-busy')==='true'){
    ++request;
    body.setAttribute('aria-busy','false');
   }
   stageFilterTab=id;
   syncTabs();
   head.querySelector('[aria-selected=true]').focus({preventScroll:true});
   body.scrollTop=0;
   if(id==='stack'&&!hw){
    body.replaceChildren(el('p','ws-empty','Checking local tools…'));
    void load();
   }else paintPanel();
  }

  // Keep drafts in this window, outside the saved document and AI context.
  // Compare with the original fields before allowing an external edit to be overwritten.
  function draftFor(key,base){
   const byId=drafts.get(wf.id)??new Map();
   drafts.set(wf.id,byId);
   const original=JSON.stringify(base);
   const remembered=byId.get(key);
   const conflict=remembered&&remembered.original!==original;
   const value=structuredClone(remembered?.value??base);
   const state=el('div','ws-draft');
   const badge=el('span','ws-hint');
   badge.setAttribute('role','status');
   const discard=btn('Discard','Discard draft',()=>{
    byId.delete(key);
    paintPanel();
   });
   state.append(badge,discard);
   function update(){
    state.hidden=!byId.has(key);
    badge.textContent=state.hidden?'':conflict?'Saved content changed. Copy your draft or discard it to load the latest version.':'Unsaved draft';
    if(key.startsWith('stage/')){
     const i=wf.stages.findIndex(st=>'stage/'+st.id===key);
     const pick=body.querySelectorAll('.ws-stage-pick')[i];
     if(pick)pick.classList.toggle('has-draft',!state.hidden);
    }
   }
   update();
   return {value,state,conflict,clear:()=>byId.delete(key),watch:(container,read)=>{
    const remember=()=>{
     const fields=read();
     if(!conflict&&JSON.stringify(fields)===original)byId.delete(key);
     else byId.set(key,{original:remembered?.original??original,value:fields});
     update();
    };
    container.addEventListener('input',remember);
    container.addEventListener('change',remember);
    return remember;
   }};
  }

  function paintBrief(){
   const meta=el('section','ws-pane ws-card ws-meta-card');
   const keys=['name','tagline','orchestrator_role','description','system_instructions','blender_templates'];
   const draft=draftFor('brief',Object.fromEntries(keys.map(key=>[key,wf[key]])));
   const saved=draft.value;
   const nameIn=el('input');nameIn.value=saved.name;nameIn.maxLength=90;
   const tagIn=el('input');tagIn.value=saved.tagline;tagIn.maxLength=140;
   const roleIn=el('input');roleIn.value=saved.orchestrator_role;roleIn.maxLength=120;
   const descIn=el('textarea');descIn.rows=3;descIn.value=saved.description;
   const instIn=el('textarea');instIn.rows=7;instIn.value=saved.system_instructions;
   const tplIn=el('input');tplIn.value=saved.blender_templates.join(', ');
   const read=()=>({
    name:nameIn.value,tagline:tagIn.value,orchestrator_role:roleIn.value,
    description:descIn.value,system_instructions:instIn.value,blender_templates:splitCsv(tplIn.value),
   });
   const saveMeta=btn('Save brief','Save workflow brief',()=>saveWorkflow(read(),'Edited workflow brief',draft.clear));
   saveMeta.className='commit';
   saveMeta.disabled=!!draft.conflict;
   const metaGrid=el('div','ws-grid-2');
   metaGrid.append(field('Workflow name',nameIn),field('Tagline',tagIn),field('Orchestrator role',roleIn),field('Blender templates',tplIn,'Separate template names with commas.'));
   const metaHead=el('div','ws-section-head');
   metaHead.append(el('h2','','Workflow brief'),saveMeta);
   meta.append(metaHead,draft.state,metaGrid,field('Description',descIn),field('System instructions',instIn));
   draft.watch(meta,read);
   return meta;
  }

  function paintPipeline(){
   const pane=el('div','ws-pane ws-pipeline');
   const split=el('div','ws-split');
   const rail=el('section','ws-card ws-stage-list-card');
   const listHead=el('div','ws-section-head');
   const add=btn('+ Add','Add pipeline stage',async()=>{
    const index=wf.stages.length+1;
    const id='stage-'+index+'-'+Date.now().toString(36);
    const next=[...wf.stages,{
     id,order:index,title:'Stage '+index,role:'Specialist',tools:[],
     description:'Describe the goal for this stage.',
     prompt_template:'Execute stage for {target}.',
     acceptance_criteria:['Output reviewed before advancing'],
     deliverables:['stage_'+index+'.json'],
     enabled:true,requires_approval:true,supports_checkpoint:true,vram_budget_gb:4,blender_template:null,
    }];
    await saveWorkflow({stages:next},'Added stage '+index,()=>{selectedStageId=id;});
   });
   const list=el('ol','ws-stage-list');
   const compact=el('select','ws-stage-select');
   compact.setAttribute('aria-label','Pipeline stage');
   const count=el('h2','','Stages');
   count.append(el('span','mono',String(wf.stages.length)));
   listHead.append(count,compact,add);
   function choose(index){
    if(busy)return;
    const id=wf.stages[index].id;
    if(selectedStageId===id)return;
    selectedStageId=id;
    paintPanel();
    body.scrollTop=0;
    const select=body.querySelector('.ws-stage-select');
    const anchor=select.clientWidth?select:body.querySelector('.ws-stage-pick[aria-current=step]');
    anchor.focus({preventScroll:true});
    if(anchor!==select)anchor.scrollIntoView({block:'nearest'});
   }
   compact.onchange=()=>choose(compact.selectedIndex);
   wf.stages.forEach((stage,i)=>{
    const selected=stage.id===selectedStageId;
    compact.append(Object.assign(el('option','',stage.order+'. '+stage.title),{value:stage.id,selected}));
    const row=el('li','ws-stage-row'+(selected?' selected':'')+(stage.enabled?'':' disabled'));
    const pick=btn('','Select stage '+stage.title,()=>choose(i));
    pick.className='ws-stage-pick';
    const dirty=drafts.get(wf.id)?.has('stage/'+stage.id);
    pick.classList.toggle('has-draft',!!dirty);
    if(dirty)compact.lastChild.textContent+=' •';
    pick.setAttribute('aria-current',selected?'step':'false');
    pick.onkeydown=e=>{
     const next={ArrowDown:Math.min(wf.stages.length-1,i+1),ArrowUp:Math.max(0,i-1),Home:0,End:wf.stages.length-1}[e.key];
     if(next===undefined)return;
     e.preventDefault();choose(next);
    };
    const meta=stage.enabled?(stage.tools||[]).map(id=>wf.software_stack.find(t=>t.id===id)?.name||id).join(' · ')||stage.role:'Disabled';
    const number=el('span','ws-stage-num mono',String(stage.order).padStart(2,'0'));
    const label=el('span','ws-stage-title',stage.title);
    const subtitle=el('span','ws-stage-meta',meta);
    subtitle.title=meta;
    pick.append(number,label,subtitle);
    pick.title=stage.title;
    row.append(pick);
    list.append(row);
   });
   rail.append(listHead,list);

   const panel=el('section','ws-card ws-stage-insp');
   const index=wf.stages.findIndex(stage=>stage.id===selectedStageId);
   const st=wf.stages[index];
   if(st){
    const move=async order=>{
     await mutate('update_stage',{stage_id:st.id,stage:{new_order:order}},'Stage moved');
    };
    const up=btn('↑','Move stage up',()=>move(index));
    const down=btn('↓','Move stage down',()=>move(index+2));
    up.title='Move up';down.title='Move down';
    up.disabled=index===0;down.disabled=index===wf.stages.length-1;
    const remove=btn('Remove','Remove stage',()=>{
     confirmChange('Remove this stage?','Remove “'+st.title+'” from '+wf.name+'? You can undo this change.','Remove stage',()=>{
      const next=wf.stages.filter(x=>x.id!==st.id);
      return saveWorkflow({stages:next},'Removed stage '+st.title,()=>{
       selectedStageId=next[Math.min(index,next.length-1)].id;
       draft.clear();
      });
     });
    });
    remove.className='ws-danger';
    remove.disabled=wf.stages.length<=1;
    const fields=['title','role','description','prompt_template','acceptance_criteria','deliverables','tools','vram_budget_gb','blender_template','enabled','requires_approval','supports_checkpoint'];
    const draft=draftFor('stage/'+st.id,Object.fromEntries(fields.map(k=>[k,st[k]])));
    const value=draft.value;
    const title=el('input');title.value=value.title;title.maxLength=80;
    const role=el('input');role.value=value.role;role.maxLength=80;
    const desc=el('textarea');desc.rows=2;desc.value=value.description;
    const prompt=el('textarea','ws-prompt-area');prompt.rows=4;prompt.value=value.prompt_template;
    const criteria=el('textarea');criteria.rows=3;criteria.value=value.acceptance_criteria.join('\n');
    const files=el('textarea');files.rows=3;files.value=value.deliverables.join('\n');
    const vram=el('input');vram.type='number';vram.min='0';vram.max='128';vram.step='0.5';vram.value=String(value.vram_budget_gb??0);
    const template=el('select');
    template.append(Object.assign(el('option','','None'),{value:''}));
    for(const t of new Set([...wf.blender_templates,value.blender_template].filter(Boolean))){
     template.append(Object.assign(el('option','',t),{value:t,selected:t===value.blender_template}));
    }
    const tools=new Set(value.tools);
    const assignment=el('details','ws-assignment');
    const summary=el('summary');
    const toolLabel=el('span','ws-tool-names');
    summary.append(el('span','','Assigned tools'),toolLabel);
    const describeTools=()=>{
     toolLabel.textContent=[...tools].map(id=>wf.software_stack.find(sw=>sw.id===id)?.name||id).join(', ')||'Choose tools';
    };
    describeTools();
    const picker=el('div','ws-chips');
    assignment.append(summary,picker);
    picker.setAttribute('role','group');
    picker.setAttribute('aria-label','Assigned tools');
    for(const sw of wf.software_stack){
     const chip=btn(sw.name,'Toggle tool '+sw.name,()=>{
      if(tools.has(sw.id))tools.delete(sw.id);else tools.add(sw.id);
      chip.setAttribute('aria-pressed',String(tools.has(sw.id)));
      describeTools();
      remember();
     },tools.has(sw.id));
     chip.className='ws-chip';
     picker.append(chip);
    }
    const enabled=checkbox('Enabled',value.enabled);
    const approval=checkbox('Requires approval',value.requires_approval);
    const checkpoint=checkbox('Checkpoints',value.supports_checkpoint);
    const read=()=>({
     title:title.value,role:role.value,description:desc.value,prompt_template:prompt.value,
     acceptance_criteria:splitLines(criteria.value),deliverables:splitLines(files.value),tools:[...tools],
     vram_budget_gb:Number(vram.value),blender_template:template.value||null,
     enabled:enabled.inp.checked,requires_approval:approval.inp.checked,supports_checkpoint:checkpoint.inp.checked,
    });
    const save=btn('Save stage','Save stage edits',async()=>{
     if(!title.value.trim()){title.focus();return toast('Name the stage first.');}
     if(!vram.reportValidity())return;
     const stage=read();
     stage.blender_template=stage.blender_template||'';
     await mutate('update_stage',{stage_id:st.id,stage},'Saved '+stage.title,draft.clear);
    });
    save.className='commit';save.disabled=!!draft.conflict;
    const heading=el('div','ws-section-head ws-stage-heading');
    const caption=el('div','ws-caption');
    caption.append(el('span','ws-hint','Stage '+st.order+' of '+wf.stages.length),el('h2','',st.title));
    heading.append(caption,save);
    const checks=el('div','ws-flags');
    checks.append(enabled.wrap,approval.wrap,checkpoint.wrap);
    const prompts=field('Stage prompt',prompt,'Use {target} for the character or project name.');
    const outputs=el('div','ws-grid-2');
    outputs.append(field('Acceptance criteria',criteria,'One check per line'),field('Deliverables',files,'One output per line'));
    const properties=el('div','ws-grid-2');
    properties.append(field('Stage title',title),field('Role',role),field('VRAM budget (GB)',vram),field('Blender template',template));
    const reorder=el('div','ws-btn-row ws-reorder');
    reorder.append(el('span','ws-hint','Stage order'),up,down,remove);
    const promptInfo=el('div','ws-prompt-info');
    promptInfo.append(prompts.lastChild,draft.state);
    panel.append(heading,prompts,promptInfo,checks);
    if(picker.childElementCount)panel.append(assignment);
    panel.append(outputs,el('h3','','Stage settings'),properties,field('Description',desc),reorder);
    const remember=draft.watch(panel,read);
    panel.onkeydown=e=>{
     if((e.ctrlKey||e.metaKey)&&e.key.toLowerCase()==='s'){
      e.preventDefault();e.stopPropagation();
      if(!busy)save.click();
     }
    };
   }else{
    panel.append(el('p','muted','Add a stage to start editing this workflow.'));
   }
   split.append(rail,panel);pane.append(split);
   return pane;
  }

  function paintStack(){
   const pane=el('div','ws-pane ws-stack');

   // Hardware probe summary
   const hwCard=el('section','ws-card');
   const hwHead=el('div','ws-section-head');
   const recheck=btn('Re-check hardware','Re-check local hardware',guarded(async()=>{
    recheck.disabled=true;recheck.textContent='Checking…';
    try{await load(true);}
    finally{recheck.disabled=false;recheck.textContent='Re-check hardware';}
   }));
   recheck.className='commit';
   hwHead.append(el('h2','','Local hardware'),recheck);

   const summary=el('div','ws-hw-grid');
   const items=[
    ['Probe mode',hw?.probe_mode==='live_probe'?'Live probe':'Offline / mock'],
    ['OS',hw?.os||'—'],
    ['GPU',hw?.gpu_name||'Not detected'],
    ['VRAM',hw?.vram_gb!=null?hw.vram_gb.toFixed(1)+' GB':'Unknown'],
    ['Effective VRAM',compat?.effective_vram_gb!=null?compat.effective_vram_gb.toFixed(1)+' GB':'Unknown'],
    ['WSL2',hw?.wsl2_available?'Available':'Not detected'],
    ['Blender',hw?.blender_detected?(hw.blender_label||'Detected'):'Not detected'],
    ['Readiness',READINESS_LABELS[compat?.overall_readiness]||compat?.overall_readiness||'—'],
   ];
   for(const [k,v] of items){
    const box=el('div','ws-stat');
    box.append(el('span','ws-stat-label',k),el('strong','mono',String(v)));
    summary.append(box);
   }
   hwCard.append(hwHead,summary);
   if(compat?.warnings?.length){
    const warnBox=el('div','ws-callout warn');
    warnBox.append(el('strong','','Compatibility & license warnings'));
    const ul=el('ul');for(const w of compat.warnings)ul.append(el('li','',w));
    warnBox.append(ul);hwCard.append(warnBox);
   }
   if(compat?.recommendations?.length){
    const recBox=el('div','ws-callout info');
    recBox.append(el('strong','','Recommendations'));
    const ul=el('ul');for(const r of compat.recommendations)ul.append(el('li','',r));
    recBox.append(ul);hwCard.append(recBox);
   }

   // Editable policy card
   const polCard=el('section','ws-card');
   const policyDraft=draftFor('policy',wf.policy);
   const p=policyDraft.value;
   const modeSel=el('select');
   for(const [v,l] of [
    ['yield_to_capture_and_agents','Yield to live capture & coding agents'],
    ['balanced','Balanced'],
    ['dedicated','Dedicated 3D workstation'],
   ]){modeSel.append(Object.assign(el('option','',l),{value:v,selected:p.gpu_scheduling_mode===v}));}
   const maxJobs=el('input');maxJobs.type='number';maxJobs.min='1';maxJobs.max='4';maxJobs.value=String(p.max_concurrent_gpu_jobs??1);
   const resVram=el('input');resVram.type='number';resVram.min='0';resVram.max='32';resVram.step='0.5';resVram.value=String(p.reserve_vram_gb??2);
   const minQ=el('input');minQ.type='number';minQ.min='0';minQ.max='10';minQ.step='0.5';minQ.value=String(p.min_quality_score??8);

   const polChecks=el('div','ws-checks-grid');
   const mk=(label,key,hint)=>{
    const c=checkbox(label,p[key],v=>{p[key]=v;},hint);
    if(['forbid_paid_apis','local_only'].includes(key))c.inp.disabled=true;
    polChecks.append(c.wrap);
   };
   mk('Forbid paid generation APIs','forbid_paid_apis','Strictly zero paid cloud generation calls.');
   mk('Local-only execution','local_only','Keep assets and models on this workstation.');
   mk('Commercial-use license checks','commercial_license_check','Flag territorial restrictions like Hunyuan3D 2.1.');
   mk('Isolated Python/CUDA envs','require_isolated_python_cuda','Avoid cross-tool dependency conflicts.');
   mk('Require visual critique','require_visual_critique','Inspect actual multi-angle rendered frames.');
   mk('Require before/after comparisons','require_before_after','Compare revisions before advancing.');
   mk('Request checkpoints','auto_checkpoint_resume','Include recovery steps in the exported instructions.');

   const readPolicy=()=>({
    ...p,gpu_scheduling_mode:modeSel.value,max_concurrent_gpu_jobs:Number(maxJobs.value),
    reserve_vram_gb:Number(resVram.value),min_quality_score:Number(minQ.value),
   });
   const savePol=btn('Save policy','Save workflow policy',()=>{
    if([maxJobs,resVram,minQ].every(n=>n.reportValidity()))return saveWorkflow({policy:readPolicy()},'Updated workflow policy',policyDraft.clear);
   });
   savePol.className='commit';
   savePol.disabled=!!policyDraft.conflict;
   const polHead=el('div','ws-section-head');
   polHead.append(el('h2','','Workflow policy'),savePol);
   const polGrid=el('div','ws-grid-2');
   polGrid.append(
    field('GPU scheduling mode',modeSel),
    field('Max concurrent GPU jobs',maxJobs),
    field('Reserved VRAM (GB)',resVram),
    field('Min passing quality score (0-10)',minQ)
   );
   polCard.append(polHead,policyDraft.state,polGrid,polChecks);
   policyDraft.watch(polCard,readPolicy);

   // Editable software stack
   const stackCard=el('section','ws-card');
   const stHead=el('div','ws-section-head');
   const addTool=btn('+ Add tool','Add software tool',()=>openAddToolModal(wf,saveWorkflow));
   const tm=typeof toolingManager!=='undefined'?toolingManager:null;
   const stBtns=el('div','ws-btn-row');
   if(tm){
    const manage=btn('Manage all tools','Open Tooling and updates',()=>settingsPage.open('tooling'));
    stBtns.append(manage);
   }
   stBtns.append(addTool);
   stHead.append(el('h2','',`Software stack (${(wf.software_stack||[]).length})`),stBtns);
   if(tm){
    const ts=tm.summary();
    const job=tm.activeJob();
    const running=job?.state==='running';
    const banner=el('div','ws-tooling-banner'+(ts.outdated>0?' has-updates':''));
    const copy=el('div','ws-tooling-copy');
    const msg=running
     ?(job.stage||'Working…')+' · '+(job.percent||0)+'%'
     :ts.outdated>0
      ?ts.outdated+(ts.outdated===1?' installed tool is out of date':' installed tools are out of date')
      :ts.missing>0
       ?ts.missing+' recommended tools not installed yet'
       :'Installed tools are up to date';
    copy.append(
     el('strong','',msg),
     el('span','ws-hint',ts.total?`${ts.installed} of ${ts.total} tools installed on this PC. Installs stay isolated from existing projects.`:'Checking local tool status…')
    );
    const bActs=el('div','ws-tooling-actions');
    const chk=btn('Check updates','Check for tool updates',guarded(async()=>{
     chk.disabled=true;chk.textContent='Checking…';
     try{await tm.load({force:true});if(!disposed&&stageFilterTab==='stack')paintPanel();}
     finally{if(chk.isConnected){chk.disabled=!native||running;chk.textContent='Check updates';}}
    }));
    chk.disabled=!native||running;
    bActs.append(chk);
    if(running){
     bActs.append(btn('Cancel','Cancel active tool operation',()=>tm.cancelActive()));
    }else{
     if(ts.outdated>0){
      const ua=btn('Update all ('+ts.outdated+')','Update all outdated tools',()=>tm.startAction('update_all',{}));
      ua.className='commit';ua.disabled=!native;
      bActs.append(ua);
     }
     if(ts.recommended_missing>0){
      const im=btn('Install missing ('+ts.recommended_missing+')','Install compatible missing tools',()=>tm.startAction('install_missing',{category:'all'}));
      if(!ts.outdated)im.className='commit';
      im.disabled=!native;
      bActs.append(im);
     }
    }
    banner.append(copy,bActs);
    stackCard.append(stHead,banner);
   }else{
    stackCard.append(stHead);
   }
   const list=el('div','ws-sw-list');
   const compatMap=new Map((compat?.tools||[]).map(t=>[t.id,t]));
   const tmRunning=!!tm?.isRunning();
   for(const sw of wf.software_stack||[]){
    const c=compatMap.get(sw.id);
    const tInfo=tm?.tool(sw.id)||null;
    const row=el('article','ws-sw-row'+(sw.enabled?'':' disabled'));
    const top=el('div','ws-sw-top');
    const left=el('div','ws-sw-title');
    left.append(el('strong','',sw.name),el('span','mono muted',sw.id));
    const badges=el('div','ws-sw-badges');
    const stKey=c?.status||(sw.enabled?'unknown_hardware':'disabled');
    badges.append(el('span','ws-pill '+stKey,STATUS_LABELS[stKey]||stKey));
    badges.append(el('span','ws-pill subtle',sw.license_spdx));
    if(sw.commercial_status==='restricted_territorial')badges.append(el('span','ws-pill license_warning','Territorial restriction'));
    if(tInfo){
     if(tInfo.status==='installing'||tInfo.status==='updating'){
      badges.append(el('span','ws-pill '+tInfo.status,tm.STATUS_LABELS[tInfo.status]));
     }else if(tInfo.update_available){
      badges.append(el('span','ws-pill outdated','Out of date · '+tm.formatVersionDiff(tInfo)));
     }else if(tInfo.installed){
      badges.append(el('span','ws-pill ok',tInfo.installed_version?'Installed v'+tInfo.installed_version:'Detected'));
     }else{
      badges.append(el('span','ws-pill subtle','Not installed'));
     }
    }else if(c?.detected){
     badges.append(el('span','ws-pill ok','Detected'));
    }
    top.append(left,badges);

    const desc=el('p','ws-sw-desc',sw.responsibility);
    const meta=el('div','ws-sw-meta',`VRAM: ${sw.min_vram_gb} GB min / ${sw.recommended_vram_gb} GB rec · Isolation: ${sw.isolation} · Platforms: ${(sw.platforms||[]).join(', ')}`);
    const lic=el('p','ws-sw-lic',sw.license_note+(c?.note?' — '+c.note:''));
    const actions=el('div','ws-sw-actions');
    const enChk=checkbox('Enabled',sw.enabled,guarded(async checked=>{
     const next=wf.software_stack.map(x=>x.id===sw.id?{...x,enabled:checked}:x);
     await saveWorkflow({software_stack:next},(checked?'Enabled ':'Disabled ')+sw.name);
    }));
    const verChk=checkbox('Tested by me',sw.e2e_verified,guarded(async checked=>{
     await mutate('mark_e2e_verified',{software_id:sw.id,verified:checked},'Updated testing status');
    }));
    const rem=btn('Remove','Remove '+sw.name,()=>{
     const count=wf.stages.filter(st=>st.tools.includes(sw.id)).length;
     const note=count?' This also unassigns it from '+count+' stage'+(count===1?'':'s')+'.':'';
     confirmChange('Remove this tool?','Remove '+sw.name+' from this workflow?'+note,'Remove tool',()=>{
      const software_stack=wf.software_stack.filter(x=>x.id!==sw.id);
      const stages=wf.stages.map(st=>({...st,tools:st.tools.filter(id=>id!==sw.id)}));
      return saveWorkflow({software_stack,stages},'Removed tool '+sw.name);
     });
    });
    rem.className='ws-danger';
    actions.append(enChk.wrap,verChk.wrap,rem);
    if(tInfo&&tInfo.install_method!=='blender_bundled'){
     const wrapInst=el('div','ws-sw-install-wrap');
     if(tInfo.status==='installing'||tInfo.status==='updating'){
      wrapInst.append(btn('Cancel','Cancel '+sw.name,()=>tm.cancelActive()));
     }else if(tInfo.update_available&&tInfo.can_update){
      const ub=btn('Update','Update '+sw.name,()=>tm.startAction('update',{tool_id:tInfo.id}));
      ub.className='commit';ub.disabled=!native||tmRunning;
      if(!native)ub.title='Open the Producer desktop app to update tools.';
      wrapInst.append(ub);
     }else if(!tInfo.installed&&tInfo.can_install){
      const ib=btn('Install','Install '+sw.name,()=>tm.confirmInstall(tInfo));
      ib.disabled=!native||tmRunning;
      if(!native)ib.title='Open the Producer desktop app to install tools.';
      wrapInst.append(ib);
     }
     if(wrapInst.childElementCount)actions.append(wrapInst);
    }
    row.append(top,desc,meta,lic,actions);
    list.append(row);
   }
   if(!list.childElementCount)list.append(el('p','muted','No external software requirements configured for this workflow.'));
   stackCard.append(list);

   pane.append(hwCard,polCard,stackCard);
   return pane;
  }

  function paintRuns(){
   const pane=el('div','ws-pane ws-runs');
   const startCard=el('section','ws-card');
   const targetIn=el('input');targetIn.placeholder='Character or asset name (e.g. Elena)';targetIn.maxLength=100;
   targetIn.setAttribute('aria-label','Character or asset name');
   const startBtn=btn('Start run','Start workflow run',guarded(async()=>{
    const target=targetIn.value.trim();if(!target)return targetIn.focus();
    await mutate('start_run',{target_name:target},'Started run for “'+target+'”',res=>{selectedRunId=res.run.run_id;});
   }));
   startBtn.className='commit';
   const startRow=el('div','ws-inline-form');startRow.append(targetIn,startBtn);
   const jumpRow=el('div','ws-jump-row');
   jumpRow.append(
    el('span','ws-hint','Open Producer workspace:'),
    btn('3D Scene','Open 3D Scene',()=>harnessArtifacts.openKind('scene_3d')),
    btn('Animation','Open Animation',()=>harnessArtifacts.openKind('animation_editor')),
    btn('Storyboard','Open Storyboard',()=>harnessArtifacts.openKind('storyboard')),
    btn('Video Scopes','Open Video Scopes',()=>harnessArtifacts.openKind('video_scopes'))
   );
   startCard.append(el('h2','','Track a production run'),
    el('p','ws-hint','Record progress and resume from saved checkpoints. Starting a run does not launch software or generate media.'),startRow,jumpRow);

   if(!wf.runs.length){
    pane.append(startCard);
    return pane;
   }
   const split=el('div','ws-split');
   const listCard=el('section','ws-card');
   listCard.append(el('h2','',`Runs (${(wf.runs||[]).length})`));
   const rList=el('div','ws-run-list');
   for(const r of wf.runs||[]){
    const pick=btn('',`Open run ${r.target_name}`,()=>{selectedRunId=r.run_id;paint();});
    pick.className='ws-run-item'+(r.run_id===selectedRunId?' selected':'');
    const latestScore=r.scores?.length?r.scores.at(-1).overall_score.toFixed(1)+'/10':'No score';
    pick.append(
     el('strong','',r.target_name),
     el('span','ws-pill '+r.status,r.status),
     el('small','mono muted',`Resumes: ${r.resume_count} · ${latestScore}`)
    );
    rList.append(pick);
   }
   listCard.append(rList);

   const detailCard=el('section','ws-card');
   const run=(wf.runs||[]).find(r=>r.run_id===selectedRunId);
   if(!run){
    detailCard.append(el('p','muted','Select a run to inspect or resume its stage checkpoints.'));
   }else{
    const rHead=el('div','ws-section-head');
    const resumeBtn=btn('Resume from checkpoint','Resume workflow run',guarded(async()=>{
     await mutate('resume_run',{run_id:run.run_id},'Resumed run “'+run.target_name+'”');
    }));
    resumeBtn.className='commit';
    resumeBtn.disabled=run.status==='completed';
    rHead.append(el('h2','',`${run.target_name} · ${run.status}`),resumeBtn);
    detailCard.append(rHead);
    const cpList=el('div','ws-cp-list');
    const titleMap=new Map((wf.stages||[]).map(s=>[s.id,s.title]));
    for(const cp of run.stages||[]){
     const row=el('div','ws-cp-row');
     const draft=draftFor('checkpoint/'+run.run_id+'/'+cp.stage_id,{status:cp.status,checkpoint_note:cp.checkpoint_note,output_refs:cp.output_refs});
     const stSel=el('select');
     for(const stVal of ['pending','running','waiting_review','completed','failed','skipped']){
      stSel.append(Object.assign(el('option','',stVal.replace('_',' ')),{value:stVal,selected:draft.value.status===stVal}));
     }
     const noteIn=el('input');noteIn.placeholder='Checkpoint note';noteIn.maxLength=600;noteIn.value=draft.value.checkpoint_note||'';
     const refsIn=el('input');refsIn.placeholder='Relative output paths, separated by commas';refsIn.value=draft.value.output_refs.join(', ');
     const read=()=>({status:stSel.value,checkpoint_note:noteIn.value,output_refs:splitCsv(refsIn.value)});
     const saveCp=btn('Save','Save checkpoint for '+cp.stage_id,()=>{
      return mutate('update_stage_run',{run_id:run.run_id,stage_id:cp.stage_id,...read()},'Saved checkpoint',draft.clear);
     });
     saveCp.disabled=!!draft.conflict;
     draft.watch(row,read);
     const title=titleMap.get(cp.stage_id)||cp.stage_id;
     stSel.setAttribute('aria-label','Status for '+title);
     noteIn.setAttribute('aria-label','Checkpoint note for '+title);
     refsIn.setAttribute('aria-label','Output references for '+title);
     row.append(
      el('div','ws-cp-head',title),
      el('small','mono muted','Attempts: '+cp.attempts),
      stSel,noteIn,refsIn,saveCp,draft.state
     );
     cpList.append(row);
    }
    detailCard.append(cpList);
   }
   split.append(listCard,detailCard);
   pane.append(startCard,split);
   return pane;
  }

  // A reference is never dereferenced. Only a file explicitly selected by
  // the operator is decoded, locally, without creating a URL or uploading it.
  function renderSlot(label,value){
   const box=el('div','ws-frame');
   const canvas=el('canvas');
   canvas.hidden=true;
   canvas.setAttribute('aria-label',label+' preview');
   const pick=el('input');pick.type='file';pick.accept='image/png,image/jpeg,image/webp';pick.hidden=true;
   const open=btn('Choose image','Choose '+label.toLowerCase()+' render',()=>pick.click());
   const ref=el('input');ref.value=value;ref.placeholder='renders/'+label.toLowerCase()+'.png';ref.maxLength=160;
   const info=el('span','ws-hint','PNG, JPEG or WebP');
   info.setAttribute('role','status');
   const tools=el('div','ws-section-head');
   tools.append(open,info);
   box.append(pick,canvas,tools,field(label+' reference',ref));
   pick.onchange=async()=>{
    const file=pick.files?.[0];if(!file)return;
    pick.value='';
    if(file.size>32*1024*1024||!['image/png','image/jpeg','image/webp'].includes(file.type)){
     info.textContent='Choose a PNG, JPEG or WebP up to 32 MB.';
     return;
    }
    open.disabled=true;
    info.textContent='Loading preview…';
    let bitmap;
    try{
     bitmap=await createImageBitmap(file);
     if(!box.isConnected)return;
     const ratio=Math.min(1,1200/Math.max(bitmap.width,bitmap.height));
     canvas.width=Math.max(1,Math.round(bitmap.width*ratio));
     canvas.height=Math.max(1,Math.round(bitmap.height*ratio));
     canvas.getContext('2d').drawImage(bitmap,0,0,canvas.width,canvas.height);
     canvas.hidden=false;
     info.textContent=bitmap.width+' × '+bitmap.height;
     open.textContent='Replace image';
     ref.value=file.name;
     ref.dispatchEvent(new Event('input',{bubbles:true}));
    }catch{
     info.textContent='Could not open that image. Choose another file.';
    }finally{bitmap?.close();open.disabled=false;}
   };
   return {box,ref};
  }

  function paintRubric(){
   const pane=el('div','ws-pane ws-rubric');

   // Rubric editor
   const rubCard=el('section','ws-card');
   const criteria=draftFor('rubric',wf.rubric);
   const dims=criteria.value;
   const dList=el('div','ws-rubric-list');
   const paintDims=()=>{
    dList.replaceChildren();
    dims.forEach((d,i)=>{
     const row=el('div','ws-dim-row');
     const labelIn=el('input');labelIn.value=d.label;labelIn.maxLength=80;labelIn.required=true;
     labelIn.oninput=()=>{d.label=labelIn.value;};
     const metric=(key,min,max)=>{
      const input=el('input');input.type='number';input.min=min;input.max=max;input.step='any';input.required=true;
      input.value=String(Number(Number(d[key]).toFixed(4)));
      input.oninput=()=>{d[key]=input.value===''?'':Number(input.value);};
      return input;
     };
     const wtIn=metric('weight','0.1','5');
     const minIn=metric('min_passing','0','10');
     const rem=btn('×','Remove '+d.label,()=>{dims.splice(i,1);rememberCriteria();paintDims();});
     rem.className='ws-danger';
     row.append(field('Dimension',labelIn),field('Weight',wtIn),field('Min pass',minIn),rem);
     dList.append(row);
    });
   };
   const rememberCriteria=criteria.watch(dList,()=>structuredClone(dims));
   paintDims();
   const addDim=btn('+ Add dimension','Add rubric dimension',()=>{
    dims.push({id:'dim-'+Date.now().toString(36),label:'New criterion',weight:1,min_passing:8});
    rememberCriteria();
    paintDims();
    dList.lastChild?.querySelector('input')?.select();
   });
   const saveRub=btn('Save rubric','Save quality rubric',()=>{
    for(const input of dList.querySelectorAll('input'))if(!input.reportValidity())return;
    return saveWorkflow({rubric:dims},'Updated quality rubric',criteria.clear);
   });
   saveRub.className='commit';
   saveRub.disabled=!!criteria.conflict;
   const rHead=el('div','ws-section-head');
   rHead.append(el('h2','','Quality criteria'),el('div','ws-btn-row'));
   rHead.lastChild.append(addDim,saveRub);
   rubCard.append(rHead,criteria.state,dList);

   // A review is an operator's observation of actual frames. Empty inputs
   // stay unscored, even when the threshold happens to be zero.
   const recCard=el('section','ws-card ws-review');
   recCard.append(el('h2','','Review renders'));
   const run=wf.runs.find(r=>r.run_id===selectedRunId);
   if(!run){
    const next=btn('Open runs','Start a run for review',()=>selectTab('runs'));
    recCard.append(el('p','muted','Choose a production run to compare frames and score a stage.'),next);
   }else if(!wf.rubric.length){
    recCard.append(el('p','muted','Add a quality criterion below and save the rubric to begin scoring.'));
   }else{
    const runSel=el('select');
    for(const r of wf.runs)runSel.append(Object.assign(el('option','',r.target_name),{value:r.run_id,selected:r.run_id===selectedRunId}));
    runSel.onchange=()=>{
     selectedRunId=runSel.value;
     paintPanel();
     body.querySelector('.ws-review select')?.focus({preventScroll:true});
    };
    const template={
     stage_id:run.stages.find(st=>st.stage_id==='visual_critique')?.stage_id||run.stages[0]?.stage_id,
     scores:Object.fromEntries(wf.rubric.map(d=>[d.id,''])),
     camera_angles:[],before_ref:'',after_ref:'',critique_notes:'',
    };
    const review=draftFor('review/'+run.run_id,template);
    const saved=review.value;
    const stageSel=el('select');
    for(const st of run.stages){
     const name=wf.stages.find(s=>s.id===st.stage_id)?.title||st.stage_id;
     stageSel.append(Object.assign(el('option','',name),{value:st.stage_id,selected:st.stage_id===saved.stage_id}));
    }
    const angleSet=new Set(saved.camera_angles);
    const angleRow=el('div','ws-chips');
    angleRow.setAttribute('role','group');
    angleRow.setAttribute('aria-label','Inspected angles');
    for(const a of ANGLES){
     const b=btn(a,'Angle '+a,()=>{
      if(angleSet.has(a))angleSet.delete(a);else angleSet.add(a);
      b.setAttribute('aria-pressed',String(angleSet.has(a)));
      remember();
      preview();
     },angleSet.has(a));
     b.className='ws-chip';angleRow.append(b);
    }
    const g1=el('div','ws-grid-2');g1.append(field('Run',runSel),field('Stage',stageSel));
    const frames=el('div','ws-grid-2 ws-frames');
    const before=renderSlot('Before',saved.before_ref),after=renderSlot('After',saved.after_ref);
    frames.append(before.box,after.box);
    const notes=el('textarea');notes.rows=3;notes.maxLength=1200;
    notes.value=saved.critique_notes;
    notes.placeholder='What changed? What needs another pass?';
    const scores=el('div','ws-grid-2 ws-ratings');
    const inputs=new Map();
    for(const dim of wf.rubric){
     const input=el('input','ws-rating');
     input.type='number';input.min='0';input.max='10';input.step='0.01';input.required=true;
     input.value=saved.scores[dim.id]??'';input.placeholder='—';
     input.setAttribute('aria-label','Score '+dim.label);
     inputs.set(dim.id,input);
     const row=el('label','ws-rating-row');
     const desc=el('span');
     desc.append(el('span','',dim.label),el('small','ws-hint','Minimum '+Number(dim.min_passing.toFixed(2))));
     row.append(desc,input);
     scores.append(row);
    }
    const read=()=>({
     stage_id:stageSel.value,
     scores:Object.fromEntries([...inputs].map(([id,input])=>[id,input.value===''?'':Number(input.value)])),
     camera_angles:[...angleSet],before_ref:before.ref.value,after_ref:after.ref.value,critique_notes:notes.value,
    });
    const previewScore=el('strong','mono ws-score-live');
    previewScore.setAttribute('role','status');
    const submit=btn('Record review','Record visual critique score',async()=>{
     if(submit.disabled)return;
     await mutate('record_score',{run_id:run.run_id,...read()},'Recorded visual review',review.clear);
    });
    submit.className='commit';
    function preview(){
     const count=[...inputs.values()].filter(input=>input.validity.valid).length;
     const done=count===inputs.size;
     previewScore.textContent=done?'Weighted score '+computeLocalWeighted(wf.rubric,read().scores).toFixed(2)+' / 10':count+' of '+inputs.size+' scored';
     submit.disabled=!!review.conflict||!done||!notes.value.trim()||
      (wf.policy.require_visual_critique&&!angleSet.size)||
      (wf.policy.require_before_after&&(!before.ref.value.trim()||!after.ref.value.trim()||before.ref.value.trim()===after.ref.value.trim()));
    }
    const foot=el('div','ws-section-head');foot.append(previewScore,submit);
    const rules=['Score each criterion from 0 to 10','add a note'];
    if(wf.policy.require_visual_critique)rules.push('choose the angles you inspected');
    if(wf.policy.require_before_after)rules.push('provide two different render references');
    const nativeComp=typeof filmDesk!=='undefined'?filmDesk.comparison():null;
    const autoBox=nativeComp?.childElementCount?el('div','ws-native-takes'):null;
    if(autoBox){
     const beforeTake=nativeComp.dataset.beforeTake||'';
     const afterTake=nativeComp.dataset.afterTake||'';
     const autoHead=el('div','ws-section-head');
     autoHead.append(el('h3','','Latest Producer renders (no upload needed)'));
     if(beforeTake&&afterTake&&beforeTake!==afterTake){
      const useRefs=btn('Use scene take refs','Use native Producer take references',()=>{
       before.ref.value='takes/'+beforeTake+'.png';
       after.ref.value='takes/'+afterTake+'.png';
       before.ref.dispatchEvent(new Event('input',{bubbles:true}));
       after.ref.dispatchEvent(new Event('input',{bubbles:true}));
       preview();
      });
      autoHead.append(useRefs);
     }else{
      autoHead.append(el('span','ws-hint','Render a second take to compare before and after.'));
     }
     autoBox.append(autoHead,nativeComp);
    }
    recCard.append(g1,el('p','ws-hint',rules.join(', ')+'.'));
    if(autoBox)recCard.append(autoBox);
    recCard.append(frames,
     el('p','ws-hint','Previews stay in this view. The review saves relative references and your observations.'),
     el('h3','','Inspected angles'),angleRow,scores,field('Review notes',notes),foot,review.state);
    const remember=review.watch(recCard,read);
    recCard.addEventListener('input',preview);
    preview();
   }

   // Persistent score history ledger
   const histCard=el('section','ws-card');
   histCard.append(el('h2','','Score history'));
   const allScores=(wf.runs||[]).flatMap(r=>(r.scores||[]).map(sc=>({...sc,target:r.target_name}))).sort((a,b)=>b.recorded_at_ms-a.recorded_at_ms);
   if(!allScores.length){
    histCard.append(el('p','muted','No quality scores recorded yet.'));
   }else{
    const list=el('div','ws-score-list');
    for(const sc of allScores){
     const row=el('div','ws-score-row');
     const stageTitle=wf.stages.find(st=>st.id===sc.stage_id)?.title||sc.stage_id;
     row.append(
      el('strong','',`${sc.target} · ${stageTitle} #${sc.iteration}`),
      el('span','ws-pill '+sc.verdict,`${sc.overall_score.toFixed(2)}/10 · ${sc.verdict}`),
      el('small','muted',(sc.camera_angles||[]).join(', ')||'—'),
      el('p','',sc.critique_notes||'—')
     );
     if(sc.before_ref||sc.after_ref){
      row.append(el('small','mono muted',`Before: ${sc.before_ref||'—'} → After: ${sc.after_ref||'—'}`));
     }
     list.append(row);
    }
    histCard.append(list);
   }

   if(run)pane.append(recCard,histCard,rubCard);
   else pane.append(recCard,rubCard);
   return pane;
  }

  function paintPanel(){
   if(disposed||!wf)return;
   const render={pipeline:paintPipeline,stack:paintStack,runs:paintRuns,rubric:paintRubric,brief:paintBrief};
   body.replaceChildren(render[stageFilterTab]());
  }

  function paint(){
   if(disposed||!wf)return;
   const focused=wrap.contains(document.activeElement)?document.activeElement:null;
   const label=focused?.getAttribute('aria-label');
   const tab=focused?.dataset.tab;
   const y=body.scrollTop;
   paintHeader();
   paintPanel();
   body.scrollTop=y;
   if(tab)head.querySelector('[aria-selected=true]')?.focus({preventScroll:true});
   else if(label)[...wrap.querySelectorAll('[aria-label]')].find(n=>n.getAttribute('aria-label')===label)?.focus({preventScroll:true});
  }

  const offTooling=typeof toolingManager!=='undefined'?toolingManager.on(()=>{
   const typing=body.contains(document.activeElement)&&document.activeElement.matches('input,textarea,select');
   if(!disposed&&wf&&stageFilterTab==='stack'&&!busy&&!typing)paintPanel();
  }):()=>{};
  void load(false);
  return ()=>{disposed=true;offTooling();mountedViews.delete(viewHandle);};
 }

 function mountHubSection(container){
  const section=el('section','ws-hub-section');
  const head=el('div','ws-section-head');
  head.append(el('h2','','AI workflows'),el('span','ws-hint','Local only'));
  const grid=el('div','ws-hub-grid');
  const list=harnessClient.state.workflows||[];
  const images={'cinematic-3d-studio':'studio3d','animated-character-shot':'animate','film-rough-cut':'film','live-show-director':'stream'};
  for(const w of list){
   const card=el('article','ws-hub-card');
   const cover=el('span','ws-cover');
   cover.dataset.art=images[w.id]||'custom';
   cover.setAttribute('aria-hidden','true');
   const info=el('div','ws-hub-info');
   const openBtn=btn(w.name,'Edit '+w.name,()=>open(w.id));
   openBtn.className='ws-hub-open';
   const title=el('h3');title.append(openBtn);
   const stats=[w.enabled_stage_count+'/'+w.stage_count+' stages','v'+w.version];
   if(w.software_count)stats.splice(1,0,w.software_count+' tools');
   if(w.latest_quality_score!=null)stats.push(w.latest_quality_score.toFixed(1)+'/10');
   const summary=el('small','ws-hint',stats.join('  ·  '));
   if(w.license_warnings_count>0)summary.append(el('span','ws-notice','  ·  '+w.license_warnings_count+' license checks'));
   info.append(title,el('p','muted',w.tagline||'Custom workflow'),summary);
   const acts=el('div','ws-btn-row');
   const cloneBtn=btn('Duplicate','Clone '+w.name,()=>openNewWorkflowModal(null,w.id));
   const isActive=harnessClient.state.activeWorkflowId===w.id;
   const useBtn=btn(isActive?'In chat':'Use in chat','Use '+w.name+' in chat',()=>{
    harnessClient.setActiveWorkflow(isActive?null:w.id);
    toast(isActive?'Removed from chat':'Attached '+w.name+' to chat');
    mountHubSection(container);
    [...container.querySelectorAll('.ws-use')][list.indexOf(w)]?.focus({preventScroll:true});
   },isActive);
   useBtn.className='ws-use';
   const edit=btn('Edit','Open '+w.name,()=>open(w.id));
   acts.append(useBtn,cloneBtn,edit);
   card.append(cover,info,acts);
   grid.append(card);
  }
  if(!list.length){
   grid.append(el('p','muted','Workflows unavailable.'),btn('Retry','Reload workflows',async()=>{
    await harnessClient.refreshWorkflows();mountHubSection(container);
   }));
  }
  section.append(head,grid);
  container.replaceChildren(section);
 }

 return {open,mountArtifact,mountHubSection,openNewWorkflowModal,notifyChanged};
})();
