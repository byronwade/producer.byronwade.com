'use strict';
// ChatGPT-inspired primary navigation shell, conversation-first home view,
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
   activity:'navActivity',
   productions:'navProductions',
   library:'navLibrary',
   team:'navTeam',
   automations:'navAutomations',
   workspaces:'navWorkspaces',
   connections:'navConnections',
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
  harnessClient.state.activeView=view;
  document.documentElement.dataset.harnessView=view;
  document.documentElement.classList.toggle('harness-chat-home',view==='chat');
  updateNavCurrent(view);
  const hub=hubEl();
  const isHub=HUB_VIEWS.includes(view)&&view!=='chat';
  if(hub){
   hub.hidden=!isHub;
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
   if(typeof applyLayout==='function'&&state.settings)applyLayout();
   await renderHub(view);
  }
  harnessArtifacts.syncLayoutFlags();
  if(typeof studioTabs!=='undefined')studioTabs.sync();
 }

 // ── Conversation-First Home Banner (above composer in center mode) ──────
 function renderChatHome(){
  const host=$('chatHomeHeader');
  if(!host)return;
  host.replaceChildren();
  const top=node('div','ch-context-row');
  const activeProd=(harnessClient.state.productions||[]).find(p=>p.id===harnessClient.state.activeProductionId)?.title
   ||harnessClient.state.productions?.[0]?.title
   ||(typeof projectDesk!=='undefined'?projectDesk.summary?.()?.title:null)
   ||'Untitled production';
  const ws=harnessClient.state.workspaces.find(w=>w.id===harnessClient.state.activeWorkspaceId);
  const prodBtn=button('Production: '+activeProd,'Switch or create production',()=>setView('productions'));
  prodBtn.className='ch-pill';
  const wsBtn=button('Workspace: '+(ws?ws.name:'None'),'Choose AI workspace',()=>setView('workspaces'));
  wsBtn.className='ch-pill';
  if(ws?.memory_approved)wsBtn.append(node('small','ch-pill-meta',ws.memory_approved+' approved'));
  top.append(prodBtn,wsBtn);

  const hero=node('div','ch-hero');
  hero.append(
   node('h1','','What are we making today?'),
   node('p','muted','Describe a cut, illustration, storyboard, 3D shot, or live studio setup. Producer opens the right environment while keeping every edit reversible.')
  );
  const starters=node('div','ch-starters');
  const prompts=[
   ['Edit a video','Open the video timeline'],
   ['Design a layered illustration','Create a layered illustration called Opening Card'],
   ['Write a script','Create a script document called Episode One'],
   ['Plan a storyboard','Create a storyboard called Key Moments'],
   ['Open 3D scene','Open a 3D scene'],
   ['Live studio','Open live production'],
  ];
  for(const [label,draft] of prompts){
   const b=button(label,label,guarded(async()=>{
    await sendChat(draft);
   }));
   b.className='ch-starter';
   starters.append(b);
  }
  host.append(top,hero,starters);
  const recent=harnessClient.state.artifacts.slice(0,4);
  if(recent.length){
   const strip=node('div','ch-recent');
   strip.append(node('span','ch-recent-label','Recent artifacts'));
   for(const a of recent){
    const chip=button(a.title,'Open '+a.title,guarded(()=>harnessArtifacts.openArtifact(a.id)));
    chip.className='ch-recent-chip';
    chip.append(node('small','',harnessClient.kindMeta(a.kind).label));
    strip.append(chip);
   }
   host.append(strip);
  }
 }

 // ── Hub Renderer ─────────────────────────────────────────────────────────
 async function renderHub(view){
  const hub=hubEl();if(!hub)return;
  if(view==='activity'){await harnessClient.refreshActivity(actFilter);return renderActivity(hub);}
  if(view==='productions'){await harnessClient.refreshProductions();return renderProductions(hub);}
  if(view==='library'){await harnessClient.refreshLibrary(libFilter);return renderLibrary(hub);}
  if(view==='team')return renderTeam(hub);
  if(view==='automations')return renderAutomations(hub);
  if(view==='workspaces'){await harnessClient.refreshWorkspaces();return renderWorkspaces(hub);}
  if(view==='connections'){await harnessClient.refreshCapabilities();return renderConnections(hub);}
 }

 function hubHeader(title,subtitle,actions=[]){
  const h=node('header','hh-head');
  const t=node('div','hh-title');
  t.append(node('h1','',title),node('p','muted',subtitle));
  const act=node('div','hh-actions');
  for(const b of actions)act.append(b);
  h.append(t,act);
  return h;
 }

 // ── Activity Hub ─────────────────────────────────────────────────────────
 function renderActivity(hub){
  const wrap=node('div','hh-page');
  wrap.append(hubHeader('Activity','Recent production events, artifact edits, AI actions and job runs.',[
   button('Refresh','Refresh activity',async()=>{await harnessClient.refreshActivity(actFilter);renderActivity(hub);}),
   button('Back to chat','Return to conversation',()=>setView('chat')),
  ]));
  const chips=node('div','hh-chips');
  for(const c of ['all','artifact','workspace','memory','production','system']){
   const b=button(c[0].toUpperCase()+c.slice(1),'Filter '+c,async()=>{
    actFilter=c;await harnessClient.refreshActivity(c);renderActivity(hub);
   },actFilter===c);
   b.className='hh-chip';chips.append(b);
  }
  const list=node('div','hh-list');
  const events=harnessClient.state.activity||[];
  for(const ev of events){
   const row=node('div','hh-row');
   const body=node('div','hh-row-main');
   body.append(node('strong','',ev.summary),node('small','muted',ev.category+' · '+harnessClient.relativeTime(ev.timestamp)));
   row.append(body);
   if(ev.artifact_id){
    row.append(button('Open','Open artifact',()=>harnessArtifacts.openArtifact(ev.artifact_id)));
   }
   list.append(row);
  }
  if(!events.length)list.append(node('div','hh-empty','No activity recorded yet. Create a production, workspace or artifact to begin your history.'));
  wrap.append(chips,list);
  hub.replaceChildren(wrap);
 }

 // ── Productions Hub ──────────────────────────────────────────────────────
 function openNewProductionModal(){
  const wrap=node('div','simple-form');
  const titleIn=node('input');titleIn.placeholder='e.g. Ridge Walk Documentary';titleIn.maxLength=120;
  const kindSel=node('select');
  for(const [k,label] of harnessClient.PRODUCTION_KINDS){
   const opt=node('option','',label);opt.value=k;kindSel.append(opt);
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
  const newBtn=button('New production','Create a new production',openNewProductionModal);
  newBtn.className='commit';
  const filmHeadBtn=button('Film','Film',()=>studioSidebar.film());
  filmHeadBtn.title='Open Film multitrack timeline';
  wrap.append(hubHeader('Productions','Persistent creative projects. Each production keeps its own scenes, timelines, revisions, assets and deliverables.',[
   newBtn,
   filmHeadBtn,
   button('Open timeline','Open video timeline',()=>harnessArtifacts.openKind('video_timeline')),
  ]));
  const grid=node('div','hh-card-grid');
  const prods=harnessClient.state.productions||[];
  for(const p of prods){
   const card=node('article','hh-card');
   const badges=node('div','hh-badges');
   badges.append(node('span','hh-badge',harnessClient.productionLabel(p.kind)));
   if(p.workspace_id){
    const ws=harnessClient.state.workspaces.find(w=>w.id===p.workspace_id);
    if(ws)badges.append(node('span','hh-badge subtle',ws.name));
   }
   const acts=node('div','hh-card-actions');
   const filmCardBtn=button('Film','Film',guarded(async()=>{
    if(projectDesk.available?.())await projectDesk.open(p.id);
    studioSidebar.film();
   }));
   filmCardBtn.title='Open Film multitrack timeline';
   acts.append(
    button('Open','Open '+p.title,guarded(async()=>{
     if(projectDesk.available?.())await projectDesk.open(p.id);
     harnessClient.state.activeProductionId=p.id;
     setView('chat');
    })),
    filmCardBtn,
    button('Timeline','Open timeline',guarded(async()=>{
     if(projectDesk.available?.())await projectDesk.open(p.id);
     harnessArtifacts.openKind('video_timeline');
    }))
   );
   card.append(badges,node('h3','',p.title),node('p','muted mono',(p.scenes||0)+' scenes · '+harnessClient.relativeTime(p.updated)),acts);
   grid.append(card);
  }
  if(!prods.length){
   const empty=node('div','hh-empty');
   empty.append(
    node('strong','','Start your first production'),
    node('p','muted','A production can be a feature film, documentary, animated film, illustration collection, YouTube video, livestream or podcast.'),
    button('Create production','Create first production',openNewProductionModal)
   );
   grid.append(empty);
  }
  wrap.append(grid);
  hub.replaceChildren(wrap);
 }

 // ── Universal Library Hub ────────────────────────────────────────────────
 async function renderLibrary(hub){
  const wrap=node('div','hh-page');
  const scanBtn=button('Scan library','Scan library folders',guarded(async()=>{
   const res=await harnessClient.call('library','scan',{});
   toast(`Scanned: ${res.added} added, ${res.updated} updated, ${res.skipped} unchanged`);
   await harnessClient.refreshLibrary(libFilter);paintResults();
  }));
  const dupeBtn=button('Find duplicates','Check duplicate media',guarded(async()=>{
   libFilter.dupes=!libFilter.dupes;
   dupeBtn.setAttribute('aria-pressed',String(libFilter.dupes));
   await paintResults();
  }),libFilter.dupes);
  const importBtn=button('Import media','Import media into timeline',()=>chooseMedia('producerFile','edit'));
  importBtn.className='commit';
  wrap.append(hubHeader('Library','Universal repository for footage, audio, images, illustrations, vectors, 3D models, scripts, storyboards, LUTs and renders.',[
   scanBtn,dupeBtn,importBtn
  ]));
  const controls=node('div','hh-toolbar');
  const search=node('input','hh-search');search.type='search';search.placeholder='Search media, tags, transcripts, provenance…';search.value=libFilter.query;
  search.setAttribute('aria-label','Search library');
  let searchTimer=0;
  search.oninput=()=>{
   libFilter.query=search.value;
   clearTimeout(searchTimer);
   searchTimer=setTimeout(async()=>{
    await harnessClient.refreshLibrary(libFilter);
    await paintResults();
   },80);
  };
  const prov=node('select','hh-select');
  prov.setAttribute('aria-label','Filter by provenance');
  for(const [v,l] of [['all','All provenance'],['real','Real footage'],['synthetic','Synthetic'],['altered','Altered']]){
   const o=node('option','',l);o.value=v;if(libFilter.provenance===v)o.selected=true;prov.append(o);
  }
  prov.onchange=async()=>{libFilter.provenance=prov.value;await harnessClient.refreshLibrary(libFilter);await paintResults();};
  controls.append(search,prov);
  const chips=node('div','hh-chips');
  const results=node('div','hh-lib-results');
  wrap.append(controls,chips,results);
  hub.replaceChildren(wrap);

  function paintChips(){
   chips.replaceChildren();
   for(const k of ['all','footage','audio','image','illustration','vector','model_3d','script','storyboard','lut','render']){
    const count=k==='all'?harnessClient.state.library.total:harnessClient.state.library.counts?.[k]||0;
    const b=button(k.replace('_',' ')+(count?' · '+count:''),'Filter '+k,async()=>{
     libFilter.kind=k;libFilter.dupes=false;dupeBtn.setAttribute('aria-pressed','false');
     await harnessClient.refreshLibrary(libFilter);await paintResults();
    },libFilter.kind===k&&!libFilter.dupes);
    b.className='hh-chip';chips.append(b);
   }
  }
  async function paintResults(){
   paintChips();
   if(libFilter.dupes){
    const d=await harnessClient.call('library','duplicates',{});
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
   for(const a of assets){
    const card=node('article','hh-asset-card'+(a.id===selectedAssetId?' selected':''));
    card.draggable=true;
    card.addEventListener('dragstart',()=>{harnessClient.state.dragAsset=a;});
    card.addEventListener('dragend',()=>{harnessClient.state.dragAsset=null;});
    card.onclick=()=>{selectedAssetId=a.id;paintResults();};
    const kindLabel=String(a.kind||'').replace(/_/g,' ');
    const badges=node('div','hh-badges');
    badges.append(node('span','hh-badge',kindLabel),node('span','hh-badge subtle',a.provenance||'real'));
    card.append(badges,node('strong','',a.name),node('small','mono muted',harnessClient.formatBytes(a.size_bytes)+' · '+a.rel_ref));
    grid.append(card);
   }
   if(!assets.length){
    const empty=node('div','hh-empty');
    empty.append(node('strong','','Library is empty'),node('p','muted','Click Scan library to index recordings, renders, shots, models and looks without duplicating original files.'));
    grid.append(empty);
   }
   body.append(grid);
   const sel=assets.find(a=>a.id===selectedAssetId);
   if(sel){
    const insp=node('aside','hh-inspector');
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
     button('Open in timeline','Open timeline',()=>harnessArtifacts.openKind('video_timeline')),
     button('Use in illustration','Create illustration with asset',()=>harnessArtifacts.createAndOpen('vector_illustration',{title:sel.name+' Layout'}))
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
  const wrap=node('div','hh-page');
  wrap.append(hubHeader('Team','Local peer-to-peer review, layout collaboration and live switching with explicit role permissions.',[
   button('Open collaboration panel','Open crew collaboration panel',()=>{if(typeof crewDesk!=='undefined')crewDesk.open();}),
  ]));
  const card=node('section','hh-card');
  card.append(
   node('h3','','Crew roles'),
   node('p','muted','Producer keeps collaboration local-first using WebRTC data channels. Hosts explicitly invite each collaborator and grant Comment, Arrange layers, Switch scenes, or Arrange and switch permissions.'),
   node('div','hh-badges',undefined)
  );
  const badges=card.lastChild;
  for(const role of ['Comment','Arrange layers','Switch scenes','Arrange and switch'])badges.append(node('span','hh-badge',role));
  const act=button('Start or join session','Launch collaboration session',()=>{if(typeof crewDesk!=='undefined')crewDesk.open();});
  act.className='commit';
  card.append(act);
  wrap.append(card);
  hub.replaceChildren(wrap);
 }

 // ── Automations Hub (bridges pluginsPage + toolDesk) ─────────────────────
 function renderAutomations(hub){
  const wrap=node('div','hh-page');
  wrap.append(hubHeader('Automations','Reusable creative workflows, offline media checks and background processing pipelines.',[
   button('New workflow','Create workflow',()=>{showRoom('plugins');$('createPlugin')?.click();}),
   button('Open workflow library','Open plugins view',()=>showRoom('plugins')),
  ]));
  const grid=node('div','hh-card-grid');
  const tools=[
   ['Find cuts','media-tools shots','Detect hard cuts, dissolves and fades on a clip.','video_timeline'],
   ['Check file','media-tools qc','Inspect black frames, silence, freeze and stream health.','video_timeline'],
   ['Make versions','media-deliver deliver','Generate YouTube, vertical, square, podcast and master copies.','video_timeline'],
   ['Transcribe words','media-transcript transcribe','Offline speech recognition with word-level timestamps.','video_timeline'],
   ['Tighten pauses','media-textedit silence','Review quiet sections before cutting as one undoable step.','video_timeline'],
   ['Auto color','media-color auto_color','Measure exposure and white balance for one-click grade suggestions.','video_timeline'],
   ['Find beats','media-sync beats','Detect tempo, beats and downbeats to mark and split clips.','video_timeline'],
   ['Live video scopes','studio-ui/scopes','WebGL2 and CPU waveform, RGB parade, vectorscope and histogram.','video_scopes'],
  ];
  for(const [title,engine,desc,targetKind] of tools){
   const c=node('article','hh-card');
   const label=targetKind==='video_scopes'?'Open scopes':'Open timeline';
   c.append(node('span','hh-badge',engine),node('h3','',title),node('p','muted',desc),
    button(label,label+' for '+title,()=>harnessArtifacts.openKind(targetKind)));
   grid.append(c);
  }
  wrap.append(grid);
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
  const newBtn=button('New workspace','Create AI workspace',openNewWorkspaceModal);
  newBtn.className='commit';
  wrap.append(hubHeader('Workspaces','Persistent AI contexts that can span multiple productions — keeping instructions, agents, references and approval-gated memory.',[newBtn]));
  const list=harnessClient.state.workspaces||[];
  if(!selectedWsId&&list.length)selectedWsId=harnessClient.state.activeWorkspaceId||list[0].id;
  const body=node('div','hh-split-body');
  const col=node('div','hh-list');
  for(const w of list){
   const row=node('button','hh-ws-item'+(w.id===selectedWsId?' selected':''));
   row.type='button';
   row.append(
    node('strong','',w.name),
    node('small','muted',`${w.memory_approved} approved · ${w.memory_draft} draft · ${w.linked_productions.length} productions`)
   );
   row.onclick=()=>{selectedWsId=w.id;renderWorkspaces(hub);};
   col.append(row);
  }
  if(!list.length)col.append(node('div','hh-empty','No workspaces yet. Create a workspace to keep visual style, instructions and approved memory across productions.'));
  body.append(col);

  if(selectedWsId){
   try{
    const res=await harnessClient.call('workspaces','get',{id:selectedWsId});
    const ws=res.workspace;
    const detail=node('section','hh-inspector');
    const isActive=harnessClient.state.activeWorkspaceId===ws.id;
    const useBtn=button(isActive?'Active workspace':'Use in chat','Activate workspace',()=>{
     harnessClient.setActiveWorkspace(ws.id);toast('Active workspace: '+ws.name);renderWorkspaces(hub);
    },isActive);
    const inst=node('textarea','he-script-body');inst.rows=4;inst.value=ws.instructions||'';inst.placeholder='Persistent creative guidance…';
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
    const addMemIn=node('input','hh-search');addMemIn.placeholder='Add memory note (enters as draft unless approved)…';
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
     node('div','he-panel-title','Production memory (only approved items reach AI)'),
     memWrap,addRow
    );
    body.append(detail);
   }catch{/* workspace may have been deleted */}
  }
  wrap.append(body);
  hub.replaceChildren(wrap);
 }

 // ── Connections Hub ──────────────────────────────────────────────────────
 function renderConnections(hub){
  const wrap=node('div','hh-page');
  wrap.append(hubHeader('Connections','AI providers, local MCP bridge, streaming channels, cameras, microphones, studio lights and external engines.',[
   button('Manage accounts','Open account settings',()=>settingsPage.open('account')),
  ]));
  const grid=node('div','hh-card-grid');
  const cards=[
   ['AI providers & models','ChatGPT/Codex, BYOK (OpenAI, Anthropic, Google, xAI, OpenRouter, Custom), Ollama & Claude Code.',()=>settingsPage.open('account')],
   ['Connected apps (MCP)','Pair external stdio MCP clients with 6-character codes and per-edit review.',()=>{if(typeof studioMcp!=='undefined')studioMcp.open();else settingsPage.open('account');}],
   ['Streaming channels','YouTube, Twitch, Kick and Discord integrations with sealed local tokens.',()=>{if(typeof channelDesk!=='undefined')channelDesk.open();else showRoom('deliver');}],
   ['Cameras & microphones','Hardware discovery, capture cards, WASAPI routing, DroidCam & multiview.',()=>harnessArtifacts.openKind('camera_control')],
   ['Studio lighting','Virtual lighting drafts and local Key Light adapter with explicit arming.',()=>harnessArtifacts.openKind('lighting_env')],
   ['Processing engine','External media tools folder (PRODUCER_PROCESSING_FOLDER).',()=>settingsPage.open('storage')],
  ];
  for(const [title,desc,run] of cards){
   const c=node('article','hh-card');
   c.append(node('h3','',title),node('p','muted',desc),button('Configure','Configure '+title,run));
   grid.append(c);
  }
  const caps=harnessClient.state.capabilities;
  if(caps){
   const note=node('p','muted he-footnote',
    `Verified runtime status: ${caps.workspace_crates.length} workspace crates production ready, ${caps.connected_media_tools.length} connected media tools (${caps.experimental_summary.wired_into_app}/${caps.experimental_summary.total} experimental crates wired). License: ${caps.license}.`
   );
   wrap.append(grid,note);
  }else{
   wrap.append(grid);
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
  const bindNav=(id,view)=>{const el=$(id);if(el)el.onclick=guarded(()=>setView(view));};
  bindNav('navActivity','activity');
  bindNav('navProductions','productions');
  bindNav('navLibrary','library');
  bindNav('navTeam','team');
  bindNav('navAutomations','automations');
  bindNav('navWorkspaces','workspaces');
  bindNav('navConnections','connections');
  harnessArtifacts.install();
  harnessClient.on(ev=>{
   if(harnessClient.state.activeView==='chat'&&(ev==='workspaces'||ev==='artifacts'||ev==='ready'))renderChatHome();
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
