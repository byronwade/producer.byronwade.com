'use strict';
// Structured Phase-1 dynamic artifact editors (strict CSP, zero inline HTML/JS).
// Supports:
// - Layered Illustration & Vector Canvas (`image_canvas` / `vector_illustration`)
// - Script Document (`script_document`)
// - Storyboard (`storyboard`)
// - Shot List (`shot_list`)
// - Production Schedule (`production_schedule`)
// - Node Graph & Compositing (`node_graph` / `compositing_env`)
// - Review Notes (`review_interface`)
// - Reference Browser notes (`browser_session`)
// - Video Scopes (`video_scopes`) & Performance Dashboard (`performance_dashboard`)
const harnessEditors=(()=>{
 const SVG_NS='http://www.w3.org/2000/svg';
 const svgEl=(tag,attrs={})=>{
  const el=document.createElementNS(SVG_NS,tag);
  for(const [k,v] of Object.entries(attrs))if(v!=null)el.setAttribute(k,String(v));
  return el;
 };
 const uid=()=>crypto.randomUUID();
 const clamp=(n,a,b)=>Math.max(a,Math.min(b,n));
 const accentHex='#4b7cf3';
 const accentCss=()=>{
  const v=typeof getComputedStyle==='function'?getComputedStyle(document.documentElement).getPropertyValue('--accent').trim():'';
  return v||accentHex;
 };
 const colorSafe=v=>/^#[0-9a-f]{6}$/i.test(String(v||''))?v:accentHex;

 // Track mounted editors by artifact ID so AI commands can operate live & undo cleanly.
 const live=new Map();
 const saveQueues=new Map();
 const editSeqs=new Map();

 function enqueueArtifactOp(id,fn){
  const prev=saveQueues.get(id)||Promise.resolve();
  const next=prev.then(fn,fn);
  saveQueues.set(id,next.catch(()=>{}));
  return next;
 }

 function downloadBlob(name,blob){
  const a=node('a');a.href=URL.createObjectURL(blob);a.download=name;
  document.body.append(a);a.click();a.remove();
  setTimeout(()=>URL.revokeObjectURL(a.href),4000);
 }

 // Build an SVG DOM representation of a layered illustration document.
 function buildIllustrationSvg(docState,selectedId,interactive=false){
  const w=Number(docState.width)||1280,h=Number(docState.height)||720;
  const svg=svgEl('svg',{viewBox:`0 0 ${w} ${h}`,class:'hi-svg','role':'img','aria-label':'Layered illustration canvas'});
  svg.append(svgEl('rect',{x:0,y:0,width:w,height:h,fill:colorSafe(docState.background||'#16181d')}));
  for(const layer of docState.layers||[]){
   if(layer.visible===false)continue;
   const g=svgEl('g',{
    'data-layer-id':layer.id,
    opacity:clamp(Number(layer.opacity??1),0,1),
    class:interactive&&layer.id===selectedId?'hi-selected':''
   });
   const fill=colorSafe(layer.fill||accentHex);
   const stroke=layer.stroke?colorSafe(layer.stroke):'none';
   const sw=Math.max(0,Number(layer.strokeWidth||0));
   const x=Number(layer.x)||0,y=Number(layer.y)||0,lw=Math.max(10,Number(layer.w)||180),lh=Math.max(10,Number(layer.h)||100);
   if(layer.type==='rect'){
    g.append(svgEl('rect',{x,y,width:lw,height:lh,rx:Number(layer.rx||0),fill,stroke,'stroke-width':sw}));
   }else if(layer.type==='ellipse'){
    g.append(svgEl('ellipse',{cx:x+lw/2,cy:y+lh/2,rx:lw/2,ry:lh/2,fill,stroke,'stroke-width':sw}));
   }else if(layer.type==='path'){
    const d=String(layer.d||`M ${x} ${y+lh} Q ${x+lw/2} ${y} ${x+lw} ${y+lh}`).replace(/[^MLHVCSQTAZmlhvcsqtaz0-9.,\s-]/g,'');
    g.append(svgEl('path',{d,fill:'none',stroke:stroke==='none'?fill:stroke,'stroke-width':sw||6,'stroke-linecap':'round'}));
   }else if(layer.type==='text'){
    const t=svgEl('text',{x,y:y+Number(layer.fontSize||48),fill,'font-family':'Inter, ui-sans-serif, system-ui, sans-serif','font-size':Number(layer.fontSize||48),'font-weight':Number(layer.fontWeight||600)});
    t.textContent=String(layer.text||'Text');
    g.append(t);
   }
   if(interactive&&layer.id===selectedId){
    g.append(svgEl('rect',{x:x-4,y:y-4,width:lw+8,height:lh+8,fill:'none',stroke:accentCss(),'stroke-width':3,'stroke-dasharray':'8 6','pointer-events':'none'}));
   }
   svg.append(g);
  }
  return svg;
 }

 function syncOpenArtifactMeta(doc,artifact){
  const open=typeof harnessArtifacts!=='undefined'&&harnessArtifacts.getDoc?.(doc.id);
  if(open&&open!==doc){
   open.version=artifact.version;
   open.versions=artifact.versions;
   open.updated_at=artifact.updated_at;
  }
 }

 function loadSerialized(id,getExisting,setDoc,fetcher){
  const seqAtEnqueue=editSeqs.get(id)||0;
  return enqueueArtifactOp(id,async()=>{
   const res=await fetcher();
   const fetched=res.artifact;
   const existingDoc=typeof getExisting==='function'?getExisting():getExisting;
   if(existingDoc&&existingDoc.id===fetched.id){
    if((editSeqs.get(id)||0)===seqAtEnqueue){
     Object.assign(existingDoc,fetched);
    }
    if(typeof setDoc==='function')setDoc(existingDoc);
    return existingDoc;
   }
   if(typeof setDoc==='function')setDoc(fetched);
   return fetched;
  });
 }

 async function saveArtifact(doc,summary,updatedBy='user'){
  const seq=(editSeqs.get(doc.id)||0)+1;
  editSeqs.set(doc.id,seq);
  const snapTitle=doc.title;
  const snapState=structuredClone(doc.state);
  return enqueueArtifactOp(doc.id,async()=>{
   const res=await harnessClient.call('artifacts','update',{
    id:doc.id,
    title:snapTitle,
    state:snapState,
    expected_version:doc.version,
    summary,
    updated_by:updatedBy,
   });
   if(editSeqs.get(doc.id)===seq){
    Object.assign(doc,res.artifact);
   }else{
    doc.version=res.artifact.version;
    doc.versions=res.artifact.versions;
    doc.updated_at=res.artifact.updated_at;
   }
   syncOpenArtifactMeta(doc,res.artifact);
   harnessClient.refreshArtifacts();
   return res.artifact;
  });
 }

 async function undoArtifact(doc){
  const seq=(editSeqs.get(doc.id)||0)+1;
  editSeqs.set(doc.id,seq);
  return enqueueArtifactOp(doc.id,async()=>{
   const res=await harnessClient.call('artifacts','undo',{id:doc.id,expected_version:doc.version});
   if(editSeqs.get(doc.id)===seq){
    Object.assign(doc,res.artifact);
   }else{
    doc.version=res.artifact.version;
    doc.versions=res.artifact.versions;
    doc.updated_at=res.artifact.updated_at;
   }
   syncOpenArtifactMeta(doc,res.artifact);
   harnessClient.refreshArtifacts();
   return res.artifact;
  });
 }

 function makeHeader(doc,extraButtons=[]){
  const head=node('header','he-head');
  const titleWrap=node('div','he-title-wrap');
  const badge=node('span','he-kind',harnessClient.kindMeta(doc.kind).label);
  const title=node('input','he-title-input');
  title.value=doc.title;title.setAttribute('aria-label','Artifact title');title.maxLength=100;
  title.onchange=guarded(async()=>{
   const next=title.value.trim();
   if(!next)return title.value=doc.title;
   doc.title=next;await saveArtifact(doc,'Renamed artifact');
   ver.textContent='v'+doc.version;
   if(typeof studioTabs!=='undefined')studioTabs.sync();
  });
  const ver=node('span','he-version mono','v'+doc.version);
  titleWrap.append(badge,title,ver);
  const actions=node('div','he-actions');
  for(const b of extraButtons)actions.append(b);
  head.append(titleWrap,actions);
  return {head,ver,title};
 }

 // ── Layered Illustration / Vector Editor ─────────────────────────────────
 function mountIllustration(host,doc){
  if(!doc.state||!Array.isArray(doc.state.layers)){
   doc.state={width:1280,height:720,background:'#16181d',layers:[]};
  }
  let selectedId=doc.state.layers.at(-1)?.id||null;
  const wrap=node('div','he-shell he-illustration');
  const undoBtn=button('Undo','Undo artifact edit',guarded(async()=>{
   await undoArtifact(doc);
   title.value=doc.title;
   ver.textContent='v'+doc.version;
   paint();
   if(typeof studioTabs!=='undefined')studioTabs.sync();
   toast('Undid illustration edit');
  }));
  const exportSvg=button('Export SVG','Export SVG file',()=>{
   const cleanSvg=buildIllustrationSvg(doc.state,null,false);
   cleanSvg.setAttribute('xmlns',SVG_NS);
   const xml='<?xml version="1.0" encoding="UTF-8"?>\n'+new XMLSerializer().serializeToString(cleanSvg);
   downloadBlob(doc.title.replace(/[^\w-]+/g,'-')+'.svg',new Blob([xml],{type:'image/svg+xml'}));
   toast('Exported SVG');
  });
  const exportPng=button('Export PNG','Export PNG file',()=>{
   const cleanSvg=buildIllustrationSvg(doc.state,null,false);
   cleanSvg.setAttribute('xmlns',SVG_NS);
   const xml=new XMLSerializer().serializeToString(cleanSvg);
   const img=new Image();
   const url=URL.createObjectURL(new Blob([xml],{type:'image/svg+xml'}));
   img.onload=()=>{
    const c=document.createElement('canvas');c.width=doc.state.width||1280;c.height=doc.state.height||720;
    c.getContext('2d').drawImage(img,0,0);URL.revokeObjectURL(url);
    c.toBlob(blob=>{if(blob){downloadBlob(doc.title.replace(/[^\w-]+/g,'-')+'.png',blob);toast('Exported PNG');}});
   };
   img.src=url;
  });
  const {head,ver,title}=makeHeader(doc,[undoBtn,exportSvg,exportPng]);

  const body=node('div','he-illu-body');
  const stage=node('div','he-canvas-stage');
  const side=node('aside','he-layers-panel');
  const addBar=node('div','he-add-bar');
  const addLayer=async(type,overrides={})=>{
   const layers=doc.state.layers;
   const layer=Object.assign({
    id:uid(),
    name:type==='rect'?'Rectangle':type==='ellipse'?'Circle':type==='path'?'Curve':'Text layer',
    type,
    x:160+(layers.length*28)%400,
    y:140+(layers.length*24)%260,
    w:type==='text'?420:220,
    h:type==='text'?76:type==='ellipse'?220:140,
    fill:type==='text'?'#f7f4ee':type==='ellipse'?accentHex:'#3478f6',
    stroke:type==='path'?'#8ec5ab':'#ffffff',
    strokeWidth:type==='path'?8:0,
    opacity:1,
    visible:true,
    locked:false,
    ...(type==='text'?{text:'New label',fontSize:48,fontWeight:600}:{}),
    ...(type==='rect'?{rx:12}:{}),
   },overrides);
   layers.push(layer);selectedId=layer.id;
   await saveArtifact(doc,'Added '+layer.name);
   ver.textContent='v'+doc.version;paint();
   return layer;
  };
  for(const [t,label] of [['rect','+ Rect'],['ellipse','+ Circle'],['text','+ Text'],['path','+ Path']]){
   addBar.append(button(label,'Add '+t+' layer',()=>addLayer(t)));
  }
  const layerList=node('div','he-layer-list');
  layerList.setAttribute('role','list');
  layerList.setAttribute('aria-label','Layers');
  const inspector=node('div','he-layer-inspector');
  side.append(node('div','he-panel-title','Layers'),addBar,layerList,inspector);

  // Drag-and-drop compatible assets from Library onto canvas.
  stage.addEventListener('dragover',e=>{e.preventDefault();stage.classList.add('he-drop-active');});
  stage.addEventListener('dragleave',()=>stage.classList.remove('he-drop-active'));
  stage.addEventListener('drop',guarded(async e=>{
   e.preventDefault();stage.classList.remove('he-drop-active');
   const asset=harnessClient.state.dragAsset;
   if(asset){
    await addLayer('rect',{name:asset.name,fill:'#2c3340',stroke:accentHex,strokeWidth:2});
    toast('Placed reference “'+asset.name+'” on canvas');
   }
  }));

  function paint(){
   undoBtn.disabled=(doc.versions?.length||0)<2;
   const svg=buildIllustrationSvg(doc.state,selectedId,true);
   // Direct manipulation: drag non-locked layers on the SVG canvas.
   let drag=null;
   svg.onpointerdown=e=>{
    const g=e.target.closest('[data-layer-id]');
    if(!g)return;
    const id=g.getAttribute('data-layer-id');
    const layer=doc.state.layers.find(l=>l.id===id);
    if(!layer)return;
    selectedId=id;paintLayers();
    if(layer.locked)return;
    const rect=svg.getBoundingClientRect();
    const sx=(doc.state.width||1280)/Math.max(1,rect.width);
    const sy=(doc.state.height||720)/Math.max(1,rect.height);
    drag={layer,x0:layer.x||0,y0:layer.y||0,px:e.clientX,py:e.clientY,sx,sy};
    svg.setPointerCapture(e.pointerId);
   };
   svg.onpointermove=e=>{
    if(!drag)return;
    drag.layer.x=Math.round(drag.x0+(e.clientX-drag.px)*drag.sx);
    drag.layer.y=Math.round(drag.y0+(e.clientY-drag.py)*drag.sy);
    paintSvgOnly();
   };
   svg.onpointerup=guarded(async()=>{
    if(!drag)return;
    const moved=drag.layer.x!==drag.x0||drag.layer.y!==drag.y0;
    const name=drag.layer.name;drag=null;
    if(moved){await saveArtifact(doc,'Moved '+name);ver.textContent='v'+doc.version;paint();}
   });
   stage.replaceChildren(svg);
   paintLayers();
  }
  function paintSvgOnly(){
   const cur=stage.querySelector('svg');
   const next=buildIllustrationSvg(doc.state,selectedId,true);
   if(cur){
    next.onpointerdown=cur.onpointerdown;
    next.onpointermove=cur.onpointermove;
    next.onpointerup=cur.onpointerup;
   }
   stage.replaceChildren(next);
  }
  function paintLayers(){
   layerList.replaceChildren();
   const layers=doc.state.layers;
   for(let i=layers.length-1;i>=0;i--){
    const l=layers[i];
    const row=node('div','he-layer-row'+(l.id===selectedId?' selected':''));
    row.setAttribute('role','listitem');
    const pick=button(l.name||'Layer','Select '+l.name,()=>{selectedId=l.id;paint();});
    pick.className='he-layer-name';
    const vis=button(l.visible===false?'Hidden':'Shown','Toggle visibility for '+l.name,async()=>{
     l.visible=l.visible===false;await saveArtifact(doc,(l.visible?'Show ':'Hide ')+l.name);ver.textContent='v'+doc.version;paint();
    },l.visible!==false);
    vis.className='he-mini-btn';
    const up=button('↑','Move layer up',async()=>{
     if(i>=layers.length-1)return;[layers[i],layers[i+1]]=[layers[i+1],layers[i]];
     await saveArtifact(doc,'Reordered '+l.name);ver.textContent='v'+doc.version;paint();
    });
    up.disabled=i>=layers.length-1;up.className='he-mini-btn';
    const del=button('×','Delete '+l.name,async()=>{
     layers.splice(i,1);if(selectedId===l.id)selectedId=layers.at(-1)?.id||null;
     await saveArtifact(doc,'Removed '+l.name);ver.textContent='v'+doc.version;paint();
    });
    del.className='he-mini-btn danger';
    row.append(pick,vis,up,del);
    layerList.append(row);
   }
   inspector.replaceChildren();
   const sel=layers.find(l=>l.id===selectedId);
   if(!sel){inspector.append(node('p','muted','Select a layer to inspect its fill, text and opacity.'));return;}
   inspector.append(node('div','he-panel-title','Inspector · '+sel.name));
   const field=(label,el)=>{const w=node('label','he-field');w.append(node('span','',label),el);return w;};
   const nameIn=node('input');nameIn.value=sel.name||'';nameIn.onchange=guarded(async()=>{sel.name=nameIn.value.trim()||sel.name;await saveArtifact(doc,'Renamed layer');ver.textContent='v'+doc.version;paint();});
   inspector.append(field('Name',nameIn));
   if(sel.type==='text'){
    const textIn=node('input');textIn.value=sel.text||'';textIn.onchange=guarded(async()=>{sel.text=textIn.value;await saveArtifact(doc,'Updated layer text');ver.textContent='v'+doc.version;paint();});
    inspector.append(field('Text',textIn));
   }
   const fillIn=node('input');fillIn.type='color';fillIn.value=colorSafe(sel.fill||accentHex);
   fillIn.onchange=guarded(async()=>{sel.fill=fillIn.value;await saveArtifact(doc,'Changed fill');ver.textContent='v'+doc.version;paint();});
   const opIn=node('input');opIn.type='range';opIn.min='0.05';opIn.max='1';opIn.step='0.05';opIn.value=String(sel.opacity??1);
   opIn.onchange=guarded(async()=>{sel.opacity=Number(opIn.value);await saveArtifact(doc,'Changed opacity');ver.textContent='v'+doc.version;paint();});
   const lockIn=node('input');lockIn.type='checkbox';lockIn.checked=!!sel.locked;
   lockIn.onchange=guarded(async()=>{sel.locked=lockIn.checked;await saveArtifact(doc,'Toggled lock');ver.textContent='v'+doc.version;paint();});
   const bgIn=node('input');bgIn.type='color';bgIn.value=colorSafe(doc.state.background||'#16181d');
   bgIn.onchange=guarded(async()=>{doc.state.background=bgIn.value;await saveArtifact(doc,'Changed background');ver.textContent='v'+doc.version;paint();});
   inspector.append(field('Fill color',fillIn),field('Opacity',opIn),field('Lock layer',lockIn),field('Canvas bg',bgIn));
  }

  // Register live API for typed AI orchestration.
  const entry={
   doc,
   getSummary:()=>({id:doc.id,kind:doc.kind,title:doc.title,layers:(doc.state.layers||[]).map(l=>({id:l.id,name:l.name,type:l.type,text:l.text,fill:l.fill,visible:l.visible!==false,x:l.x,y:l.y}))}),
   applyAction:async(op,args)=>{
    const before=structuredClone(doc.state);
    let summary=op;
    if(op==='add_layer'){
     const l=await addLayer(args.layer?.type||'rect',args.layer||{});
     summary='Added layer “'+l.name+'”';
    }else if(op==='update_layer'){
     const hint=String(args.layer?.id||args.layer?.name||'').toLowerCase();
     const target=doc.state.layers.find(l=>l.id===args.layer?.id||String(l.name||'').toLowerCase().includes(hint)||args.layer?.type&&l.type===args.layer.type)||doc.state.layers.find(l=>l.id===selectedId)||doc.state.layers.at(-1);
     if(!target)throw Error('No matching layer found in this illustration.');
     for(const k of ['name','text','fill','stroke','opacity','visible','locked','x','y','w','h','fontSize']){
      if(args.layer?.[k]!==undefined)target[k]=args.layer[k];
     }
     selectedId=target.id;
     await saveArtifact(doc,'Updated layer “'+target.name+'”','assistant');
     ver.textContent='v'+doc.version;paint();summary='Updated layer “'+target.name+'”';
    }else if(op==='remove_layer'){
     const idx=doc.state.layers.findIndex(l=>l.id===args.layer?.id||String(l.name||'').toLowerCase()===String(args.layer?.name||'').toLowerCase());
     if(idx<0)throw Error('Layer not found.');
     const [removed]=doc.state.layers.splice(idx,1);
     selectedId=doc.state.layers.at(-1)?.id||null;
     await saveArtifact(doc,'Removed layer “'+removed.name+'”','assistant');
     ver.textContent='v'+doc.version;paint();summary='Removed layer “'+removed.name+'”';
    }
    const after=structuredClone(doc.state);
    return {summary,undo:async back=>{
     doc.state=structuredClone(back?before:after);
     await saveArtifact(doc,back?'Undo AI illustration edit':'Redo AI illustration edit','user');
     ver.textContent='v'+doc.version;paint();
    }};
   }
  };
  live.set(doc.id,entry);

  body.append(stage,side);
  wrap.append(head,body);
  host.replaceChildren(wrap);
  paint();
  return ()=>{if(live.get(doc.id)===entry)live.delete(doc.id);};
 }

 // ── Script Document Editor ───────────────────────────────────────────────
 function mountScript(host,doc){
  if(!Array.isArray(doc.state?.scenes))doc.state={scenes:[]};
  const wrap=node('div','he-shell');
  const toBoard=button('Create Storyboard','Create storyboard from script',guarded(async()=>{
   const frames=doc.state.scenes.map((s,i)=>({
    id:uid(),number:i+1,title:s.heading||'Scene '+(i+1),description:s.action||s.dialogue||'',
    camera:'35mm · Medium',duration_s:Number(s.duration_s)||4,color:['#2b3648','#3d2f28','#273a32','#3b3042'][i%4]
   }));
   await harnessArtifacts.createAndOpen('storyboard',{title:doc.title+' · Storyboard',state:{frames},split:true});
  }));
  const addScene=button('+ Scene','Add script scene',guarded(async()=>{
   doc.state.scenes.push({id:uid(),heading:'INT. LOCATION — DAY',action:'',dialogue:'',duration_s:6});
   await saveArtifact(doc,'Added scene');ver.textContent='v'+doc.version;paint();
  }));
  const {head,ver}=makeHeader(doc,[addScene,toBoard]);
  const list=node('div','he-script-list');
  function paint(){
   list.replaceChildren();
   for(const [i,s] of doc.state.scenes.entries()){
    const card=node('article','he-script-scene');
    const heading=node('input','he-script-heading');heading.value=s.heading||'';heading.placeholder='INT. STUDIO — DAY';
    heading.onchange=guarded(async()=>{s.heading=heading.value;await saveArtifact(doc,'Updated scene heading');ver.textContent='v'+doc.version;});
    const action=node('textarea','he-script-body');action.rows=2;action.value=s.action||'';action.placeholder='Visual action and camera framing…';
    action.onchange=guarded(async()=>{s.action=action.value;await saveArtifact(doc,'Updated scene action');ver.textContent='v'+doc.version;});
    const dialogue=node('textarea','he-script-body');dialogue.rows=2;dialogue.value=s.dialogue||'';dialogue.placeholder='Spoken dialogue or narration…';
    dialogue.onchange=guarded(async()=>{s.dialogue=dialogue.value;await saveArtifact(doc,'Updated scene dialogue');ver.textContent='v'+doc.version;});
    const foot=node('div','he-script-foot');
    const dur=node('input');dur.type='number';dur.min='1';dur.max='3600';dur.value=String(s.duration_s||6);
    dur.onchange=guarded(async()=>{s.duration_s=Number(dur.value)||6;await saveArtifact(doc,'Updated duration');ver.textContent='v'+doc.version;});
    const del=button('Remove','Remove scene '+(i+1),async()=>{doc.state.scenes.splice(i,1);await saveArtifact(doc,'Removed scene');ver.textContent='v'+doc.version;paint();});
    del.className='he-mini-btn danger';
    foot.append(node('span','muted','Duration (s)'),dur,del);
    card.append(node('span','mono he-scene-num','Scene '+(i+1)),heading,action,dialogue,foot);
    list.append(card);
   }
   if(!doc.state.scenes.length)list.append(node('p','muted','No scenes yet. Add a scene to begin structuring your script.'));
  }
  wrap.append(head,list);host.replaceChildren(wrap);paint();
 }

 // ── Storyboard Grid Editor ───────────────────────────────────────────────
 function mountStoryboard(host,doc){
  if(!Array.isArray(doc.state?.frames))doc.state={frames:[]};
  const wrap=node('div','he-shell');
  const openTimeline=button('Open timeline','Open video timeline',()=>harnessArtifacts.openKind('video_timeline',{split:true}));
  const addFrame=button('+ Frame','Add storyboard frame',guarded(async()=>{
   const n=doc.state.frames.length+1;
   doc.state.frames.push({id:uid(),number:n,title:'Shot '+n,description:'Describe action and lighting.',camera:'35mm · Medium',duration_s:4,color:['#2b3648','#3d2f28','#273a32','#3b3042'][n%4]});
   await saveArtifact(doc,'Added storyboard frame');ver.textContent='v'+doc.version;paint();
  }));
  const {head,ver}=makeHeader(doc,[addFrame,openTimeline]);
  const grid=node('div','he-board-grid');
  function paint(){
   grid.replaceChildren();
   for(const [i,f] of doc.state.frames.entries()){
    const card=node('article','he-board-card');
    const thumb=node('div','he-board-thumb');
    thumb.style.background=colorSafe(f.color||'#2b3648');
    thumb.append(node('span','mono','#'+(i+1)),node('small','',f.camera||'35mm'));
    const title=node('input','he-inline-input');title.value=f.title||'';
    title.onchange=guarded(async()=>{f.title=title.value;await saveArtifact(doc,'Updated frame');ver.textContent='v'+doc.version;});
    const desc=node('textarea','he-script-body');desc.rows=2;desc.value=f.description||'';
    desc.onchange=guarded(async()=>{f.description=desc.value;await saveArtifact(doc,'Updated frame notes');ver.textContent='v'+doc.version;});
    const meta=node('div','he-script-foot');
    meta.append(node('span','mono muted',(f.duration_s||4)+'s'),button('×','Delete frame '+(i+1),async()=>{doc.state.frames.splice(i,1);await saveArtifact(doc,'Deleted frame');ver.textContent='v'+doc.version;paint();}));
    card.append(thumb,title,desc,meta);
    grid.append(card);
   }
  }
  wrap.append(head,grid);host.replaceChildren(wrap);paint();
 }

 // ── Table Editor for Shot List & Production Schedule ─────────────────────
 function mountTable(host,doc,key,columns,emptyRow){
  if(!Array.isArray(doc.state?.[key]))doc.state={[key]:[]};
  const wrap=node('div','he-shell');
  const add=button('+ Add row','Add row',guarded(async()=>{
   doc.state[key].push({...emptyRow,id:uid()});
   await saveArtifact(doc,'Added row');ver.textContent='v'+doc.version;paint();
  }));
  const {head,ver}=makeHeader(doc,[add]);
  const tableWrap=node('div','he-table-wrap');
  function paint(){
   const table=node('table','he-table');
   const trHead=node('tr');
   for(const [,label] of columns)trHead.append(node('th','',label));
   trHead.append(node('th','',''));
   table.append(node('thead'),node('tbody'));
   table.tHead.append(trHead);
   for(const [i,row] of doc.state[key].entries()){
    const tr=node('tr');
    for(const [col] of columns){
     const td=node('td');const inp=node('input','he-cell-input');inp.value=row[col]??'';
     inp.onchange=guarded(async()=>{row[col]=inp.value;await saveArtifact(doc,'Updated '+col);ver.textContent='v'+doc.version;});
     td.append(inp);tr.append(td);
    }
    const delTd=node('td');
    delTd.append(button('×','Delete row',async()=>{doc.state[key].splice(i,1);await saveArtifact(doc,'Removed row');ver.textContent='v'+doc.version;paint();}));
    tr.append(delTd);
    table.tBodies[0].append(tr);
   }
   tableWrap.replaceChildren(table);
  }
  wrap.append(head,tableWrap);host.replaceChildren(wrap);paint();
 }

 // ── Node Graph / Compositing Editor ──────────────────────────────────────
 function mountNodeGraph(host,doc){
  if(!Array.isArray(doc.state?.nodes))doc.state={nodes:[],edges:[]};
  const wrap=node('div','he-shell');
  const addNode=button('+ Effect node','Add effect node',guarded(async()=>{
   const n={id:'n-'+uid().slice(0,6),title:'Color / FX',kind:'effect',x:120+(doc.state.nodes.length*65)%520,y:160+(doc.state.nodes.length*45)%220,enabled:true,params:{strength:0.5}};
   const prev=doc.state.nodes.at(-1);
   doc.state.nodes.push(n);
   if(prev)doc.state.edges.push({from:prev.id,to:n.id});
   await saveArtifact(doc,'Added node');ver.textContent='v'+doc.version;paint();
  }));
  const {head,ver}=makeHeader(doc,[addNode]);
  const canvas=node('div','he-node-canvas');
  function paint(){
   canvas.replaceChildren();
   const svg=svgEl('svg',{viewBox:'0 0 920 420',class:'he-node-wires'});
   const byId=new Map(doc.state.nodes.map(n=>[n.id,n]));
   for(const e of doc.state.edges||[]){
    const a=byId.get(e.from),b=byId.get(e.to);if(!a||!b)continue;
    const x1=(a.x||0)+180,y1=(a.y||0)+42,x2=(b.x||0),y2=(b.y||0)+42,mx=(x1+x2)/2;
    svg.append(svgEl('path',{d:`M ${x1} ${y1} C ${mx} ${y1}, ${mx} ${y2}, ${x2} ${y2}`,fill:'none',stroke:accentCss(),'stroke-width':2.5,opacity:0.75}));
   }
   canvas.append(svg);
   for(const n of doc.state.nodes){
    const card=node('div','he-node'+(n.enabled===false?' off':''));
    card.style.left=(n.x||40)+'px';card.style.top=(n.y||80)+'px';
    const tog=button(n.enabled===false?'Bypassed':'Active','Toggle '+n.title,async()=>{
     n.enabled=n.enabled===false;await saveArtifact(doc,'Toggled '+n.title);ver.textContent='v'+doc.version;paint();
    },n.enabled!==false);
    tog.className='he-mini-btn';
    card.append(node('small','mono',n.kind||'node'),node('strong','',n.title||'Node'),tog);
    canvas.append(card);
   }
  }
  wrap.append(head,canvas);host.replaceChildren(wrap);paint();
 }

 // ── Review Notes Editor ──────────────────────────────────────────────────
 function mountReview(host,doc){
  mountTable(host,doc,'notes',[['timecode','Timecode'],['author','Author'],['text','Note'],['status','Status']],{timecode:'00:00:00',author:'Reviewer',text:'',status:'open'});
 }

 // ── Reference Browser Notes ──────────────────────────────────────────────
 function mountBrowser(host,doc){
  const wrap=node('div','he-shell');
  const {head}=makeHeader(doc,[]);
  const body=node('div','he-info-body');
  body.append(node('p','muted',doc.state?.note||'Store local reference links and visual notes here. External web browsing is sandboxed outside the main desktop CSP.'));
  wrap.append(head,body);host.replaceChildren(wrap);
 }

 // ── Video Scopes & Performance Dashboard ─────────────────────────────────
 function paintScopePattern(canvas,kind){
  const w=canvas.width,h=canvas.height,ctx=canvas.getContext('2d');
  if(!ctx)return;
  if(kind==='ramp'){
   for(let i=0;i<256;i++){
    ctx.fillStyle=`rgb(${i},${i},${i})`;
    const x0=Math.floor(i*w/256),x1=Math.ceil((i+1)*w/256);
    ctx.fillRect(x0,0,Math.max(1,x1-x0),h);
   }
   return;
  }
  const bars=[[1,1,1],[1,1,0],[0,1,1],[0,1,0],[1,0,1],[1,0,0],[0,0,1],[0,0,0]];
  bars.forEach((c,i)=>{
   const r=Math.round(c[0]*0.75*255),g=Math.round(c[1]*0.75*255),b=Math.round(c[2]*0.75*255);
   ctx.fillStyle=`rgb(${r},${g},${b})`;
   ctx.fillRect(i*w/8,0,w/8,h);
  });
 }

 function readElementGrade(el){
  const filter=el?.style?.filter||'';
  const match=filter.match(/url\(\s*["']?#([^"')]+)["']?\s*\)/);
  if(!match)return null;
  const mat=document.getElementById(match[1])?.querySelector('feColorMatrix');
  const values=mat?.getAttribute('values')?.trim();
  return values||null;
 }

 function resolveScopeSource(mode,fallbackCanvas){
  if(mode==='bars75')return {el:fallbackCanvas,pattern:'bars75',label:'Test signal · 75% RGB color bars'};
  if(mode==='ramp')return {el:fallbackCanvas,pattern:'ramp',label:'Test signal · Gray ramp'};
  const visible=el=>!!el&&!el.hidden&&!el.closest('[hidden]');
  const readableMedia=el=>{
   const src=el.currentSrc||el.getAttribute('src')||'';
   if(!src)return false;
   if(/^(?:data:|blob:)/i.test(src))return true;
   try{return new URL(src,location.href).origin===location.origin||el.crossOrigin==='anonymous';}catch{return false;}
  };
  const readyVideo=v=>visible(v)&&v.readyState>=2&&v.videoWidth>0&&readableMedia(v);
  const readyImg=img=>visible(img)&&img.naturalWidth>0&&img.naturalHeight>0&&readableMedia(img);
  const readyCanvas=c=>visible(c)&&c.width>0&&c.height>0;
  const plane=$('moviePlane');
  if(visible(plane)){
   const proofs=[...plane.querySelectorAll('.movie-proof-content video:not(.movie-compare), .movie-proof-content img:not(.movie-compare)')].filter(el=>el.tagName==='VIDEO'?readyVideo(el):readyImg(el));
   if(proofs.length)return {el:proofs.at(-1),pattern:'',label:'Rendered preview'};
   const layers=[...plane.querySelectorAll('[data-layer] video, [data-layer] img')].filter(el=>el.tagName==='VIDEO'?readyVideo(el):readyImg(el));
   if(layers.length){
    const layerZ=el=>{
     const wrap=el.closest('[data-layer]');
     if(!wrap)return 0;
     const cs=Number(getComputedStyle(wrap).zIndex);
     return Number.isFinite(cs)?cs:(Number(wrap.style.zIndex)||0);
    };
    const ranked=layers.map((el,order)=>({el,z:layerZ(el),order}));
    ranked.sort((a,b)=>b.z-a.z||b.order-a.order);
    return {el:ranked[0].el,pattern:'',label:'Timeline layer'};
   }
  }
  for(const [id,label] of [['clipPlayer','Clip preview'],['outputVideo','Export preview']]){
   const v=$(id);
   if(readyVideo(v))return {el:v,pattern:'',label};
  }
  for(const [id,check,label] of [['livePreviewImg',readyImg,'Live program'],['previewHold',readyCanvas,'Live program'],['scenePreviewImg',readyImg,'Scene preview'],['designStream',readyImg,'Design canvas']]){
   const el=$(id);
   if(check(el))return {el,pattern:'',label};
  }
  return {el:null,pattern:'',label:'No active preview'};
 }

 function mountScopes(host,doc){
  const wrap=node('div','he-shell');
  const sourceBadge=node('span','he-scope-source-badge','Checking source…');
  sourceBadge.setAttribute('role','status');
  const modeSel=node('select','hh-select');
  modeSel.setAttribute('aria-label','Scope signal source');
  for(const [val,label] of [['auto','Active preview'],['bars75','75% RGB color bars'],['ramp','Gray ramp']]){
   const opt=node('option','',label);opt.value=val;modeSel.append(opt);
  }
  let mode=['auto','bars75','ramp'].includes(doc.state?.source)?doc.state.source:'auto';
  modeSel.value=mode;
  const {head,ver}=makeHeader(doc,[sourceBadge,modeSel]);
  const mount=node('div','he-scopes-mount');
  wrap.append(head,mount);
  host.replaceChildren(wrap);

  const fallback=document.createElement('canvas');
  fallback.width=640;fallback.height=360;
  let cancelled=false,instance=null,currentEl=undefined,currentPattern='',currentLabel='',currentGrade=null,timer=0;

  const setBadge=src=>{
   if(sourceBadge.textContent!==src.label)sourceBadge.textContent=src.label;
   const state=src.el?(src.el===fallback?'test':'live'):'empty';
   if(sourceBadge.dataset.state!==state)sourceBadge.dataset.state=state;
   currentLabel=src.label;
  };

  const syncSource=()=>{
   if(cancelled||!instance||!mount.isConnected||document.hidden||mount.closest('[hidden]'))return;
   const next=resolveScopeSource(mode,fallback);
   if(next.label!==currentLabel)setBadge(next);
   if(next.el!==currentEl||(next.el===fallback&&next.pattern!==currentPattern)){
    if(next.el===fallback)paintScopePattern(fallback,next.pattern);
    currentEl=next.el;
    currentPattern=next.pattern;
    currentGrade=readElementGrade(currentEl);
    instance.setSource(next.el).start();
    return;
   }
   const nextGrade=readElementGrade(currentEl);
   if(nextGrade!==currentGrade){
    currentGrade=nextGrade;
    instance.refresh();
   }
  };

  modeSel.onchange=guarded(async()=>{
   mode=modeSel.value;
   if(!doc.state||typeof doc.state!=='object')doc.state={};
   doc.state.source=mode;
   syncSource();
   await saveArtifact(doc,'Changed scope source');
   ver.textContent='v'+doc.version;
  });

  import('./scopes/scopes.js').then(({createScopes})=>{
   if(cancelled||!mount.isConnected)return;
   const initial=resolveScopeSource(mode,fallback);
   if(initial.el===fallback)paintScopePattern(fallback,initial.pattern);
   currentEl=initial.el;
   currentPattern=initial.pattern;
   currentGrade=readElementGrade(currentEl);
   setBadge(initial);
   instance=createScopes(mount,{source:initial.el,mode:'all',fps:15,live:true,grade:()=>readElementGrade(currentEl)});
   instance.start();
   timer=setInterval(()=>{if(mode==='auto')syncSource();},400);
  }).catch(err=>{
   if(cancelled)return;
   mount.replaceChildren(node('p','he-info-body muted','Live video scopes could not load: '+String(err?.message||err)));
  });

  return ()=>{
   cancelled=true;
   clearInterval(timer);
   try{instance?.destroy();}catch{}
   instance=null;
  };
 }

 function mountPerf(host,doc){
  const wrap=node('div','he-shell');
  const {head}=makeHeader(doc,[]);
  const grid=node('div','he-metrics-grid');
  const stats=[
   ['Capture mode',state.studio?.obs_mode||'mock'],
   ['Active scene',state.studio?.active_scene||'—'],
   ['Audio sources',String((state.studio?.studio?.audio_sources||[]).length)],
   ['Indexed assets',String(harnessClient.state.library?.total||0)],
   ['Saved artifacts',String(harnessClient.state.artifacts?.length||0)],
   ['Conversations',String(harnessClient.state.conversations?.length||0)],
   ['Workspaces',String(harnessClient.state.workspaces?.length||0)],
   ['Runtime',state.studio?.obs_version||'33.0.3'],
  ];
  for(const [label,val] of stats){
   const c=node('div','he-metric-row');
   c.append(node('span','muted',label),node('strong','mono',val));
   grid.append(c);
  }
  wrap.append(head,grid);host.replaceChildren(wrap);
 }

 function mount(host,doc){
  switch(doc.kind){
   case 'image_canvas':
   case 'vector_illustration': return mountIllustration(host,doc);
   case 'script_document': return mountScript(host,doc);
   case 'storyboard': return mountStoryboard(host,doc);
   case 'shot_list': return mountTable(host,doc,'shots',[['code','Code'],['description','Description'],['lens','Lens'],['camera','Camera'],['lighting','Lighting'],['status','Status']],{code:'02A',description:'',lens:'35mm',camera:'Cam A',lighting:'',status:'Planned'});
   case 'production_schedule': return mountTable(host,doc,'items',[['day','Day'],['time','Time'],['title','Task'],['owner','Owner'],['status','Status']],{day:'Day 1',time:'12:00',title:'',owner:'',status:'Scheduled'});
   case 'node_graph':
   case 'compositing_env': return mountNodeGraph(host,doc);
   case 'review_interface': return mountReview(host,doc);
   case 'browser_session': return mountBrowser(host,doc);
   case 'video_scopes': return mountScopes(host,doc);
   case 'performance_dashboard': return mountPerf(host,doc);
   default: return mountPerf(host,doc);
  }
 }

 return {
  mount,
  saveArtifact,
  loadSerialized,
  getLive:id=>live.get(id),
  activeIllustration:()=>[...live.values()].find(v=>v.doc.kind==='vector_illustration'||v.doc.kind==='image_canvas')||null,
  allLive:()=>[...live.values()].map(v=>v.getSummary()),
 };
})();
