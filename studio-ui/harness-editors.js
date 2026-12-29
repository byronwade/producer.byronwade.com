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
   if(interactive&&layer.locked)g.dataset.locked='true';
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
   doc.title=next;badge.hidden=doc.title===badge.textContent;await saveArtifact(doc,'Renamed artifact');
   ver.textContent='v'+doc.version;
   if(typeof studioTabs!=='undefined')studioTabs.sync();
  });
  const ver=node('span','he-version mono','v'+doc.version);
  badge.hidden=doc.title===badge.textContent;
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
  wrap.dataset.kind=doc.kind;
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
  const shapeIcons={
   rect:'M3 5h18v14H3z',
   ellipse:'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0z',
   text:'M5 8V4h14v4M12 4v16m-4 0h8',
   path:'M5 17Q7 2 18 6M2 17h5v5H2zM17 3h5v5h-5z',
  };
  for(const [t,label] of [['rect','Rectangle'],['ellipse','Circle'],['text','Text'],['path','Path']]){
   const add=button(label,'Add '+t+' layer',()=>addLayer(t));
   add.prepend(deskGlyph(shapeIcons[t]));
   addBar.append(add);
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
   // Keep the capture owner mounted for the whole gesture. Preview a
   // translation on the selected group and save only a completed move.
   let drag=null;
   svg.onpointerdown=e=>{
    if(drag||e.button!==0||!e.isPrimary)return;
    const id=e.target.closest('[data-layer-id]')?.getAttribute('data-layer-id');
    const layer=doc.state.layers.find(l=>l.id===id);
    if(!layer)return;
    selectedId=id;
    const next=buildIllustrationSvg(doc.state,selectedId,true);
    svg.replaceChildren(...next.childNodes);
    paintLayers();
    const matrix=svg.getScreenCTM();
    if(layer.locked||!matrix)return;
    const inverse=matrix.inverse();
    const start=new DOMPoint(e.clientX,e.clientY).matrixTransform(inverse);
    const selected=svg.querySelector('.hi-selected');
    svg.setPointerCapture(e.pointerId);
    drag={id:e.pointerId,start,inverse,selected,layer};
    svg.classList.add('dragging');
   };
   function offset(e){
    const point=new DOMPoint(e.clientX,e.clientY).matrixTransform(drag.inverse);
    return [Math.round(point.x-drag.start.x),Math.round(point.y-drag.start.y)];
   }
   svg.onpointermove=e=>{
    if(drag?.id!==e.pointerId)return;
    const [dx,dy]=offset(e);
    drag.selected.setAttribute('transform','translate('+dx+' '+dy+')');
   };
   svg.onpointercancel=svg.onlostpointercapture=e=>{
    if(drag?.id!==e.pointerId)return;
    drag.selected.removeAttribute('transform');
    drag=null;
    svg.classList.remove('dragging');
   };
   svg.onpointerup=guarded(async e=>{
    if(drag?.id!==e.pointerId)return;
    const [dx,dy]=offset(e);
    const {layer,selected}=drag;
    drag=null;
    svg.classList.remove('dragging');
    if(!dx&&!dy){selected.removeAttribute('transform');return;}
    selected.setAttribute('transform','translate('+dx+' '+dy+')');
    layer.x=(Number(layer.x)||0)+dx;
    layer.y=(Number(layer.y)||0)+dy;
    await saveArtifact(doc,'Moved '+layer.name);
    ver.textContent='v'+doc.version;
    paint();
   });
   stage.replaceChildren(svg);
   paintLayers();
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
    pick.setAttribute('aria-pressed',String(selectedId===l.id));
    pick.title=l.name||'Layer';
    pick.replaceChildren(deskGlyph(shapeIcons[l.type]||shapeIcons.rect),node('span','',pick.title));
    const vis=button('','Toggle visibility for '+l.name,async()=>{
     l.visible=l.visible===false;await saveArtifact(doc,(l.visible?'Show ':'Hide ')+l.name);ver.textContent='v'+doc.version;paint();
    },l.visible!==false);
    vis.className='he-mini-btn';
    vis.title=(l.visible===false?'Show ':'Hide ')+(l.name||'layer');
    vis.append(deskGlyph(l.visible===false?'M3 3l18 18M4 7Q1 10 1 12q8 12 17 5M9 5q8-2 14 7l-2 3':'M2 12Q12-3 22 12 12 27 2 12ZM15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0z'));
    const up=button('↑','Move layer up',async()=>{
     if(i>=layers.length-1)return;[layers[i],layers[i+1]]=[layers[i+1],layers[i]];
     await saveArtifact(doc,'Reordered '+l.name);ver.textContent='v'+doc.version;paint();
    });
    up.disabled=i>=layers.length-1;up.className='he-mini-btn';
    up.title='Move up';up.replaceChildren(deskGlyph('M5 12l7-7 7 7M12 5v14'));
    const del=button('×','Delete '+l.name,async()=>{
     layers.splice(i,1);if(selectedId===l.id)selectedId=layers.at(-1)?.id||null;
     await saveArtifact(doc,'Removed '+l.name);ver.textContent='v'+doc.version;paint();
    });
    del.className='he-mini-btn danger';
    del.title='Delete layer';del.replaceChildren(deskGlyph('M4 6h16M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7'));
    row.append(pick,vis,up,del);
    layerList.append(row);
   }
   inspector.replaceChildren();
   const sel=layers.find(l=>l.id===selectedId);
   if(!sel){inspector.append(node('p','muted','Select a layer to inspect its fill, text and opacity.'));return;}
   inspector.append(node('div','he-panel-title','Properties'));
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
   inspector.append(field('Fill color',fillIn),field('Opacity',opIn),field('Lock layer',lockIn),field('Canvas',bgIn));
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
  wrap.dataset.kind=doc.kind;
  const toBoard=button('Create storyboard','Create storyboard from script',guarded(async()=>{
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
    const name='Scene '+(i+1);
    heading.setAttribute('aria-label',name+' heading');
    dur.setAttribute('aria-label',name+' duration in seconds');
    const duration=node('label','he-duration');
    duration.append('Duration',dur,'sec');
    foot.append(duration,del);
    const lines=node('div','he-script-lines');
    for(const [label,field] of [['Action',action],['Dialogue',dialogue]]){
     const block=node('label','he-script-block');
     field.setAttribute('aria-label',name+' '+label.toLowerCase());
     block.append(node('span','muted',label),field);
     lines.append(block);
    }
    card.append(node('span','mono he-scene-num',name),heading,lines,foot);
    list.append(card);
   }
   if(!doc.state.scenes.length)list.append(node('p','muted','No scenes yet. Add a scene to begin structuring your script.'));
  }
  wrap.append(head,list);host.replaceChildren(wrap);paint();
 }

 // ── Storyboard Grid Editor ───────────────────────────────────────────────
 // A framing diagram, not a generated shot or a media preview. The
 // construction lines stay in the board UI, outside the document model.
 function framingGuide(camera){
  const svg=svgEl('svg',{viewBox:'0 0 320 180','aria-hidden':'true',class:'he-framing'});
  const scale=/wide/i.test(camera)?0.64:/close/i.test(camera)?2.25:1.35;
  const horizon=svgEl('path',{d:'M0 124L52 87 90 108 133 81 164 102 200 94 229 107 277 65 320 95V180H0Z',fill:'currentColor',opacity:.13});
  const light=svgEl('circle',{cx:85,cy:62,r:23,fill:'currentColor',opacity:.38});
  const ground=svgEl('path',{d:'M0 162L36 139 110 142 201 115 280 129 320 120V180H0Z',fill:'currentColor',opacity:.18});
  const figure=svgEl('g',{transform:'translate(214 61) scale('+scale+')',fill:'currentColor',opacity:.85});
  figure.append(svgEl('ellipse',{cx:0,cy:0,rx:13,ry:17}),
   svgEl('path',{d:'M-7 10L-8 18 -23 24Q-30 27-31 40L-35 85 -28 85 -20 44 -17 77 -18 137 -6 137 0 87 7 137 18 137 17 78 20 44 28 85 35 85 31 40Q30 27 23 24L8 18 7 10Z'}));
  const marks=svgEl('path',{d:'M106.7 0V180 M213.3 0V180 M0 60H320 M0 120H320',stroke:'currentColor',opacity:.36,'stroke-dasharray':'4 4'});
  svg.append(light,horizon,ground,figure,marks);
  return svg;
 }
 function mountStoryboard(host,doc){
  if(!Array.isArray(doc.state?.frames))doc.state={frames:[]};
  const wrap=node('div','he-shell');
  wrap.dataset.kind=doc.kind;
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
    thumb.style.setProperty('--board-color',colorSafe(f.color||'#2b3648'));
    const camera=f.camera||'35mm';
    thumb.append(framingGuide(camera),node('span','mono','Shot '+String(i+1).padStart(2,'0')),
     node('small','',camera+' · Framing guide'));
    const title=node('input','he-inline-input');title.value=f.title||'';
    title.setAttribute('aria-label','Frame '+(i+1)+' title');
    title.onchange=guarded(async()=>{f.title=title.value;await saveArtifact(doc,'Updated frame');ver.textContent='v'+doc.version;});
    const desc=node('textarea','he-script-body');desc.rows=2;desc.value=f.description||'';
    desc.setAttribute('aria-label','Frame '+(i+1)+' notes');
    desc.onchange=guarded(async()=>{f.description=desc.value;await saveArtifact(doc,'Updated frame notes');ver.textContent='v'+doc.version;});
    const meta=node('div','he-script-foot');
    meta.append(node('span','mono muted',(f.duration_s||4)+' sec'),button('Remove','Delete frame '+(i+1),async()=>{doc.state.frames.splice(i,1);await saveArtifact(doc,'Deleted frame');ver.textContent='v'+doc.version;paint();}));
    card.append(thumb,title,desc,meta);
    grid.append(card);
   }
   if(!doc.state.frames.length)grid.append(node('p','muted','Add a frame to start planning your shots.'));
  }
  wrap.append(head,grid);host.replaceChildren(wrap);paint();
 }

 // ── Table Editor for Shot List & Production Schedule ─────────────────────
 function mountTable(host,doc,key,columns,emptyRow){
  if(!Array.isArray(doc.state?.[key]))doc.state={[key]:[]};
  const wrap=node('div','he-shell');
  wrap.dataset.kind=doc.kind;
  const add=button('+ Add row','Add row',guarded(async()=>{
   doc.state[key].push({...emptyRow,id:uid()});
   await saveArtifact(doc,'Added row');ver.textContent='v'+doc.version;paint();
  }));
  const {head,ver}=makeHeader(doc,[add]);
  const tableWrap=node('div','he-table-wrap');
  tableWrap.tabIndex=0;
  tableWrap.setAttribute('role','region');
  tableWrap.setAttribute('aria-label',harnessClient.kindMeta(doc.kind).label);
  function paint(){
   const table=node('table','he-table');
   const trHead=node('tr');
   table.setAttribute('aria-label',doc.title);
   for(const [col,label] of columns){
    const th=node('th','',label);
    th.dataset.column=col;th.scope='col';trHead.append(th);
   }
   const actions=node('th');
   actions.scope='col';actions.setAttribute('aria-label','Row actions');
   trHead.append(actions);
   table.append(node('thead'),node('tbody'));
   table.tHead.append(trHead);
   for(const [i,row] of doc.state[key].entries()){
    const tr=node('tr');
    for(const [col,label] of columns){
     const td=node('td');const inp=node('input','he-cell-input');inp.value=row[col]??'';
     inp.setAttribute('aria-label',label+', row '+(i+1));
     inp.onchange=guarded(async()=>{row[col]=inp.value;await saveArtifact(doc,'Updated '+col);ver.textContent='v'+doc.version;});
     td.append(inp);tr.append(td);
    }
    const delTd=node('td');
    delTd.append(button('×','Delete row '+(i+1),async()=>{doc.state[key].splice(i,1);await saveArtifact(doc,'Removed row');ver.textContent='v'+doc.version;paint();}));
    tr.append(delTd);
    table.tBodies[0].append(tr);
   }
   tableWrap.replaceChildren(table);
   if(!doc.state[key].length)tableWrap.append(node('p','he-empty muted','No rows yet. Add a row to get started.'));
  }
  wrap.append(head,tableWrap);host.replaceChildren(wrap);paint();
 }

 // ── Node Graph / Compositing Editor ──────────────────────────────────────
 function mountNodeGraph(host,doc){
  if(!Array.isArray(doc.state?.nodes))doc.state={nodes:[],edges:[]};
  const wrap=node('div','he-shell');
  wrap.dataset.kind=doc.kind;
  const addNode=button('+ Effect node','Add effect node',guarded(async()=>{
   const n={id:'n-'+uid().slice(0,6),title:'Color / FX',kind:'effect',x:120+(doc.state.nodes.length*65)%520,y:160+(doc.state.nodes.length*45)%220,enabled:true,params:{strength:0.5}};
   const prev=doc.state.nodes.at(-1);
   doc.state.nodes.push(n);
   if(prev)doc.state.edges.push({from:prev.id,to:n.id});
   await saveArtifact(doc,'Added node');ver.textContent='v'+doc.version;paint();
  }));
  const {head,ver}=makeHeader(doc,[addNode]);
  const canvas=node('div','he-node-canvas');
  canvas.tabIndex=0;
  canvas.setAttribute('role','region');
  canvas.setAttribute('aria-label','Node graph');
  function paint(){
   canvas.replaceChildren();
   const svg=svgEl('svg',{viewBox:'0 0 920 420',class:'he-node-wires'});
   const byId=new Map(doc.state.nodes.map(n=>[n.id,n]));
   for(const e of doc.state.edges||[]){
    const a=byId.get(e.from),b=byId.get(e.to);if(!a||!b)continue;
    const x1=(a.x??40)+180,y1=(a.y??80)+42,x2=(b.x??40),y2=(b.y??80)+42,mx=(x1+x2)/2;
    svg.append(svgEl('path',{d:`M ${x1} ${y1} C ${mx} ${y1}, ${mx} ${y2}, ${x2} ${y2}`,fill:'none',stroke:accentCss(),'stroke-width':2.5,opacity:0.75}));
   }
   canvas.append(svg);
   for(const n of doc.state.nodes){
    const card=node('div','he-node'+(n.enabled===false?' off':''));
    card.style.left=(n.x??40)+'px';card.style.top=(n.y??80)+'px';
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
  wrap.dataset.kind=doc.kind;
  const {head}=makeHeader(doc,[]);
  const body=node('div','he-info-body');
  body.append(node('span','he-reference-art'),node('h2','','Reference notes'),
   node('p','muted',doc.state?.note||'No reference notes in this document.'));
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
  wrap.dataset.kind=doc.kind;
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
  wrap.dataset.kind=doc.kind;
  const {head}=makeHeader(doc,[]);
  const grid=node('div','he-metrics-grid');
  const refresh=button('Refresh','Refresh snapshot',paint);
  head.querySelector('.he-actions').append(refresh);
  function paint(){
   grid.replaceChildren();
   const stats=[
    ['Studio',[
     ['Capture mode',state.studio?.obs_mode?.replaceAll('_',' ')||'—'],
     ['Active scene',state.studio?.active_scene||'—'],
     ['Audio sources',state.studio?.studio?.audio_sources?.length??'—'],
     ['Runtime',state.studio?.obs_version||'—'],
    ]],
    ['Workspace',[
     ['Indexed assets',harnessClient.state.library?.total??'—'],
     ['Saved artifacts',harnessClient.state.artifacts?.length??'—'],
     ['Conversations',harnessClient.state.conversations?.length??'—'],
     ['Workspaces',harnessClient.state.workspaces?.length??'—'],
    ]],
   ];
   for(const [heading,rows] of stats){
    const group=node('section');
    const metrics=node('dl');
    group.append(node('h2','',heading),metrics);
    for(const [label,val] of rows){
     const c=node('div','he-metric-row');
     c.append(node('dt','muted',label),node('dd','mono',String(val)));
     metrics.append(c);
    }
    grid.append(group);
   }
   grid.append(node('p','muted','Local snapshot · '+new Date().toLocaleTimeString()));
  }
  paint();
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
