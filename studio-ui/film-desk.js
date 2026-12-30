'use strict';
// A film is one versioned script. The board and shot list are live projections,
// so a change in any view cannot leave behind an outdated copy of a scene.
const filmDesk=(()=>{
 const fields=['heading','action','dialogue','duration_s','camera','lens','lighting'];
 const limit={heading:180,action:2400,dialogue:2400,camera:180,lens:60,lighting:240};
 const views=new Set(), tabs=new Map(), selection=new Map();
 const project=()=>typeof projectDesk!=='undefined'?projectDesk.summary?.()?.id||null:null;
 const workspace=()=>harnessClient.state.activeWorkspaceId||null;
 const eligible=doc=>doc?.kind==='script_document'&&(doc.production_id||null)===project()&&(doc.workspace_id||null)===workspace();
 const scenes=doc=>Array.isArray(doc?.state?.scenes)?doc.state.scenes:[];
 const ref=doc=>({id:doc.id,version:doc.version,title:doc.title});
 const time=n=>n>=60?Math.floor(n/60)+'m '+Math.round(n%60)+'s':Math.round(n*10)/10+'s';
 const number=i=>String(i+1).padStart(2,'0');
 let attached=null,focusNew=false;
 function current(){
  const active=typeof harnessArtifacts!=='undefined'?harnessArtifacts.activeDoc():null;
  if(eligible(active))return active;
  const cached=attached&&harnessArtifacts.getDoc(attached);
  return eligible(cached)?cached:null;
 }
 function recent(){
  return current()||harnessClient.state.artifacts.find(eligible);
 }
 function focusPrompt(){
  const input=$('chatPrompt');
  if(!input)return;
  input.focus({preventScroll:true});
  if(!input.value)input.placeholder=focusNew?'Describe your film, a character, or the opening scene…':'Tell Producer what to change…';
 }
 async function direct(fresh=false){
  if(fresh){focusNew=true;attached=null;harnessClient.state.activeArtifactId=null;}
  await harnessShell.setView('chat');
  focusPrompt();
 }
 async function open(view='script',fresh=false){
  const film=!fresh&&recent();
  if(!film)return direct(true);
  tabs.set(film.id,view);
  return harnessArtifacts.openArtifact(film.id);
 }
 function clean(s,max){
  if(typeof s!=='string'||s.length>max||/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f\u202a-\u202e\u2066-\u2069]/.test(s))
   throw Error('Choose shorter plain text for this scene.');
  return s.replace(/\r\n?/g,'\n');
 }
 function sceneInput(source,original=null){
  if(!source||typeof source!=='object'||Array.isArray(source)||!Object.keys(source).length||
     Object.keys(source).some(k=>!fields.includes(k)))throw Error('Use only the supported scene fields.');
  const next=original?structuredClone(original):{id:crypto.randomUUID(),heading:'',action:'',dialogue:'',duration_s:6};
  for(const [key,input] of Object.entries(source)){
   if(key==='duration_s'){
    if(!Number.isFinite(input)||input<.1||input>3600)throw Error('Choose a scene length from 0.1 to 3,600 seconds.');
    next[key]=input;
   // The gateway reserves "camera" for a media file. Store shot
   // direction as plain framing text on every platform.
   }else next[key==='camera'?'framing':key]=clean(input,limit[key]);
  }
  if(!original&&!(next.action.trim()||next.dialogue.trim()))throw Error('Write the action or dialogue for each scene.');
  return next;
 }
 function projected(scene,i){
  const row={number:i+1};
  for(const key of fields){
   const value=key==='camera'?(scene.framing??scene.camera):scene[key];
   if(value!=null)row[key]=key==='duration_s'?Number(value):String(value).slice(0,limit[key]);
  }
  return row;
 }
 // Only the active production and workspace can contribute screenplay text.
 // Long scripts get a window around the selected scene plus an outline.
 function context(){
  const doc=current();
  if(focusNew&&!doc)return {new_film:true};
  if(!doc)return null;
  const rows=scenes(doc),index=Math.min(selection.get(doc.id)||0,Math.max(0,rows.length-1));
  const start=Math.max(0,index-2);
  const page=rows.slice(start,start+5).map((s,j)=>{
   const v=projected(s,j+start);
   if(v.camera){v.framing=v.camera;delete v.camera;}
   if(j+start!==index)for(const k of ['action','dialogue'])v[k]=v[k]?.slice(0,350);
   return v;
  });
  return {...ref(doc),direction:String(doc.state.direction||'').slice(0,1200),scene_count:rows.length,
   selected_scene:rows.length?index+1:null,scenes:page,view:tabs.get(doc.id)||'script',
   rendered_takes:takes(doc).length};
 }
 async function getCurrent(){
  const candidate=recent();
  if(!candidate)return null;
  const result=await harnessClient.call('artifacts','get',{id:candidate.id});
  if(!eligible(result.artifact))throw Error('The production changed. Inspect the active film again.');
  return result.artifact;
 }
 async function inspect(args={}){
  const doc=await getCurrent();
  if(!doc)return {film:null,next:'Create a film with a title, creative direction and ordered screenplay scenes.'};
  const rows=scenes(doc),offset=args.offset??0,n=args.limit??6;
  const page=rows.slice(offset,offset+n).map((s,i)=>projected(s,offset+i));
  return {film:{...ref(doc),direction:String(doc.state.direction||'').slice(0,1200),
   scene_count:rows.length,duration_s:rows.reduce((t,s)=>t+(Number(s.duration_s)||0),0),
   scenes:page,next_offset:offset+n<rows.length?offset+n:null,
   takes:takes(doc).map(t=>({number:rows.findIndex(s=>s.id===t.label)+1})).filter(t=>t.number>0)}};
 }
 function signature(){
  const film=recent();
  return film?[film.id,film.version,film.updated_at,selection.get(film.id),[...views].some(v=>v.doc.id===film.id&&v.dirty())]:[];
 }
 function assertCurrent(id,version){
  const doc=recent();
  if(doc?.id!==id||doc.version!==version||[...views].some(v=>v.doc.id===id&&v.dirty()))
   throw Error('The film changed. Inspect the latest script before editing.');
 }
 async function prepare(a){
  const op=a.op;
  if(op==='create'){
   if(!Array.isArray(a.scenes)||!a.scenes.length||a.scenes.length>300)throw Error('Write one to 300 screenplay scenes.');
   const title=clean(a.title,100).trim();
   if(!title)throw Error('Name the film.');
   return {op,title,state:{direction:clean(a.direction??'',1200),scenes:a.scenes.map(s=>sceneInput(s))},project:project(),workspace:workspace()};
  }
  const doc=await getCurrent();
  if(!doc)throw Error('No film is open in this production.');
  if((a.film_id&&a.film_id!==doc.id)||a.expected_version!==doc.version)throw Error('The script changed. Read the latest version.');
  assertCurrent(doc.id,doc.version);
  const state=structuredClone(doc.state),rows=state.scenes;
  const index=a.number-1;
  if(op==='direction')state.direction=clean(a.direction,1200);
  else if(op==='append_scene'){
   if(rows.length>=300)throw Error('This script already has 300 scenes.');
   rows.push(sceneInput(a.scene));
  }else{
   if(!Number.isInteger(index)||!rows[index])throw Error('Choose a scene number from this script.');
   if(op==='edit_scene')rows[index]=sceneInput(a.scene,rows[index]);
   else if(op==='remove_scene'&&rows.length>1)rows.splice(index,1);
   else throw Error('Keep at least one scene in the film.');
  }
  if(JSON.stringify(state)===JSON.stringify(doc.state))throw Error('This change is already in the script.');
  return {op,doc,title:doc.title,state,index:op==='append_scene'?rows.length-1:index,project:project(),workspace:workspace()};
 }
 async function apply(edit,check=()=>{},tracker=null){
  check();
  if(edit.project!==project()||edit.workspace!==workspace())throw Error('The production changed.');
  let doc;
  if(edit.op==='create'){
   doc=await harnessArtifacts.createAndOpen('script_document',{title:edit.title,state:edit.state,createdBy:'assistant'});
  }else{
   const before=edit.doc;
   assertCurrent(before.id,before.version);
   const next=await harnessClient.call('artifacts','update',{id:before.id,expected_version:before.version,state:edit.state,
    updated_by:'assistant',summary:'Updated film '+(edit.op==='direction'?'direction':'scene '+(edit.index+1))});
   doc=next.artifact;
   if(Number.isInteger(edit.index))selection.set(doc.id,Math.min(edit.index,scenes(doc).length-1));
   await harnessClient.refreshArtifacts();
   if(eligible(doc))await harnessArtifacts.openArtifact(doc.id);
  }
  if(!eligible(doc))throw Error('The production changed. Check its saved script.');
  attached=doc.id;focusNew=false;
  const shared=tracker&&(!tracker.id||tracker.id===doc.id)?tracker:{id:doc.id,version:doc.version};
  shared.id=doc.id;shared.version=doc.version;
  const undo=edit.doc?async(back,verify=()=>{})=>{
   verify();assertCurrent(doc.id,shared.version);
   const restored=await harnessClient.call('artifacts','update',{id:doc.id,expected_version:shared.version,
    state:back?edit.doc.state:edit.state,summary:back?'Undo AI film edit':'Restore AI film edit'});
   shared.version=restored.artifact.version;
   await harnessClient.refreshArtifacts();
   if(eligible(restored.artifact))await harnessArtifacts.openArtifact(doc.id);
  }:null;
  return {doc,undo};
 }
 async function action(a,run){
  if(a.op==='open'){
   await open(a.view||'script');
   run.steps.push({label:'Open film',detail:a.view||'script'});
   return recent()?'Opened the film.':'Ready for your film direction.';
  }
  const tracked=run.film;
  const target=a.film_id??tracked?.id??run.ctx?.harness?.film?.id;
  const sameTracked=tracked&&(!target||tracked.id===target);
  const expected=sameTracked&&(a.expected_version==null||a.expected_version===tracked.baseVersion||a.expected_version===tracked.version)
   ?tracked.version
   :(a.expected_version??run.ctx?.harness?.film?.version);
  const planned=await prepare({...a,film_id:target,expected_version:expected});
  const tracker=sameTracked?tracked:{id:planned.doc?.id||target||null,version:expected,baseVersion:a.op==='create'?1:planned.doc?.version};
  const {doc,undo}=await apply(planned,()=>{},tracker);
  tracker.id=doc.id;tracker.version=doc.version;
  if(tracker.baseVersion==null)tracker.baseVersion=doc.version;
  run.film=tracker;
  const n=scenes(doc).length;
  run.steps.push({label:a.op==='create'?'Wrote the screenplay':'Updated the film',detail:doc.title+' · '+n+' scenes',undo});
  return '“'+doc.title+'” has '+n+' scene'+(n===1?'':'s')+'. Its storyboard and shot list use the same script.';
 }

 const takes=doc=>(doc?.source_refs||[]).filter(r=>r.kind==='film_take');
 function renderTarget(){
  const doc=current();
  if(!doc)return null;
  const selected=scenes(doc)[selection.get(doc.id)||0];
  if(!selected?.id)return null;
  return {id:doc.id,scene_id:selected.id,production_id:doc.production_id,workspace_id:doc.workspace_id};
 }
 async function linkTake(target,id){
  if(!target||!id)return;
  try{
   const res=await harnessClient.call('artifacts','link_take',{...target,take_id:id});
   const doc=harnessArtifacts.getDoc(target.id);
   if(doc)doc.source_refs=res.source_refs;
   for(const v of views)if(v.doc.id===target.id)v.refreshTakes();
  }catch{
   toast('The render is in Animation. Its original scene could not be linked.');
  }
 }
 function completed(id){
  for(const view of views)if(takes(view.doc).some(r=>r.id===id))view.refreshTakes();
 }
 // Sample only a native, generated poster. Never turn a pixel diagnostic
 // into an artistic verdict or send a picture through chat or MCP.
 function inspectPixels(image){
  const sample=document.createElement('canvas');
  sample.width=96;sample.height=54;
  const cx=sample.getContext('2d',{willReadFrequently:true});
  cx.drawImage(image,0,0,96,54);
  const pixels=cx.getImageData(0,0,96,54).data;
  let n=0,low=255,high=0,sum=0;
  for(let i=0;i<pixels.length;i+=4){
   if(pixels[i+3]<16)continue;
   const y=.2126*pixels[i]+.7152*pixels[i+1]+.0722*pixels[i+2];
   low=Math.min(low,y);high=Math.max(high,y);sum+=y;n++;
  }
  if(!n)return 'Check the transparent frame';
  if(high-low<5)return 'Check the nearly uniform frame';
  return 'Mean luma '+Math.round(100*sum/(n*255))+'%';
 }
 async function showTake(host,entry,label){
  const item=node('figure','film-take');
  const info=node('figcaption','',label+' · Checking render…');
  item.append(info);host.append(item);
  try{
   const job=await shotDesk.filmTake(entry.id);
   if(!item.isConnected)return;
   if(!job.poster){info.textContent=label+' · '+job.state;return;}
   const image=node('img');
   image.alt=label+' · '+(job.name||'Rendered take');
   image.src=job.poster;
   await image.decode();
   if(!item.isConnected)return;
   item.prepend(image);
   info.textContent=label+' · '+inspectPixels(image);
  }catch{info.textContent=label+' · Preview unavailable';}
 }
 function comparison(doc=current()){
  const box=node('section','film-comparison');
  if(!doc)return box;
  const rows=scenes(doc);
  const target=rows[selection.get(doc.id)||0];
  const refs=takes(doc).filter(r=>r.label===target?.id).slice(-2);
  if(!refs.length)return box;
  if(refs.length===2){
   box.dataset.beforeTake=refs[0].id;
   box.dataset.afterTake=refs[1].id;
  }else{
   box.dataset.afterTake=refs[0].id;
  }
  box.append(node('h3','',target.heading||'Scene renders'));
  const images=node('div','film-pair');
  box.append(images);
  refs.forEach((r,i)=>void showTake(images,r,refs.length===2&&!i?'Previous':'Latest'));
  return box;
 }

 function mount(host,doc,framingGuide){
  if(!Array.isArray(doc.state?.scenes))throw Error('The script has no scene list. Its contents were left intact.');
  if(eligible(doc)){attached=doc.id;focusNew=false;}
  const root=node('section','he-shell film-page');
  root.dataset.kind='script_document';
  const bar=node('header','film-bar');
  const navigation=node('div','film-tabs');navigation.setAttribute('role','tablist');navigation.setAttribute('aria-label','Film views');
  const actions=node('div','film-actions');
  const page=node('div','film-scroll');
  const status=node('span','film-status');status.setAttribute('role','status');
  const notice=node('div','film-alert');notice.hidden=true;notice.setAttribute('role','alert');
  const article=node('article','film-doc');page.append(article);
  const stats=node('div','film-stats');
  let view=tabs.get(doc.id)||'script',dirty=false,saving=null,timer,conflict=false,disposed=false,menu;
  let generation=0;
  const viewHandle={doc,dirty:()=>dirty||!!saving,refreshTakes,flush};
  views.add(viewHandle);
  const touch=()=>{
   if(conflict)return;
   dirty=true;generation++;if(typeof harnessEditors!=='undefined')harnessEditors.noteEdit?.(doc.id);status.textContent='Editing';
   clearTimeout(timer);
   timer=setTimeout(()=>{void flush().catch(()=>{});},850);
  };
  function saveFailure(err){
   conflict=true;
   status.textContent='Unsaved';
   notice.hidden=false;
   notice.replaceChildren(node('span','',String(err.message||err)),
    button('Save a copy','Save my changes as a new film',async()=>{
     const copy=structuredClone(doc.state);
     const title=doc.title.slice(0,91)+' · Copy';
     await harnessArtifacts.createAndOpen('script_document',{title,state:copy,createdBy:'user'});
    }),button('Reload','Discard unsaved changes and reload',()=>{
     clearTimeout(timer);dirty=false;conflict=false;
     return harnessArtifacts.openArtifact(doc.id);
    }));
  }
  async function flush(){
   clearTimeout(timer);
   if(conflict)throw Error('Save your script as a copy or reload the latest edit first.');
   if(saving){await saving;return dirty?flush():undefined;}
   if(!dirty)return;
   const ticket=generation;
   const snapshot={...doc,state:structuredClone(doc.state)};
   status.textContent='Saving…';
   saving=harnessEditors.saveArtifact(snapshot,'Edited screenplay').then(result=>{
    doc.version=result.version;doc.versions=result.versions;doc.updated_at=result.updated_at;
    dirty=ticket!==generation;
    status.textContent=dirty?'Editing':'Saved';
    undo.disabled=!doc.versions||doc.versions.length<2;
    if(!disposed&&typeof studioTabs!=='undefined')studioTabs.sync();
   }).catch(e=>{saveFailure(e);throw e;}).finally(()=>{saving=null;});
   await saving;
   if(dirty)return flush();
  }
  const undo=button('Undo','Undo film edit',async()=>{
   await flush();
   if((doc.versions?.length||0)<2)return;
   root.inert=true;
   try{
    await harnessEditors.undoArtifact(doc);
    status.textContent='Undone';paint();
   }finally{root.inert=false;}
  });
  const ask=button('Direct with AI','Direct with AI',async()=>{
   await flush();attached=doc.id;focusNew=false;
   if($('aiPanel').hidden&&typeof toggleAI==='function')toggleAI(true);
   if(innerWidth<900||!$('chatPrompt')?.getClientRects().length)await direct();
   else focusPrompt();
  });
  ask.className='commit film-ask';
  actions.append(status,undo,ask);
  bar.append(navigation,actions);
  root.append(bar,notice,page);
  host.replaceChildren(root);
  function summarize(){
   const rows=scenes(doc);
   stats.textContent=rows.length+' scene'+(rows.length===1?'':'s')+'  ·  '+time(rows.reduce((t,s)=>t+Number(s.duration_s||0),0));
   const n=takes(doc).length;
   if(n)stats.append('  ·  '+n+' take'+(n===1?'':'s'));
  }
  function refreshTakes(){
   if(disposed)return;
   summarize();
   for(const holder of article.querySelectorAll('[data-film-takes]')){
    const sid=holder.dataset.filmTakes;
    const refs=takes(doc).filter(r=>r.label===sid).slice(-2);
    const board=holder.closest('.film-frame');
    if(!refs.length)continue;
    holder.replaceChildren();
    for(const [i,r] of (board?refs.slice(-1):refs).entries())
     void showTake(holder,r,!board&&refs.length>1&&i===0?'Previous':'Latest');
   }
  }
  const switchView=next=>{
   closeMenu();
   view=next;tabs.set(doc.id,next);
   for(const b of navigation.children){
    const on=b.dataset.filmView===view;
    b.setAttribute('aria-selected',String(on));b.tabIndex=on?0:-1;
   }
   paint();page.scrollTop=0;
  };
  for(const [key,title] of [['script','Script'],['board','Storyboard'],['shots','Shots']]){
   const b=button(title,'Film '+title.toLowerCase(),()=>switchView(key));
   b.setAttribute('role','tab');b.dataset.filmView=key;
   navigation.append(b);
  }
  navigation.onkeydown=e=>{
   const items=[...navigation.children],idx=items.indexOf(e.target);
   const i={ArrowRight:(idx+1)%3,ArrowLeft:(idx+2)%3,Home:0,End:2}[e.key];
   if(idx<0||i===undefined)return;
   e.preventDefault();
   items[i].click();items[i].focus();
  };
  function closeMenu(){
   if(menu)menu.remove();
   menu=null;
  }
  function showMenu(anchor,index){
   closeMenu();
   const box=node('div','film-menu');box.setAttribute('role','menu');
   box.setAttribute('aria-label','Scene commands');
   menu=box;
   const add=(label,fn)=>{
    const b=button(label,label,async()=>{closeMenu();await fn();});
    b.setAttribute('role','menuitem');
    box.append(b);
    return b;
   };
   add('Direct this scene',()=>{selection.set(doc.id,index);ask.click();});
   add('Draft 3D shot for scene',async()=>{
    selection.set(doc.id,index);
    await flush().catch(()=>{});
    if(typeof studioSidebar!=='undefined'&&studioSidebar.animate)await studioSidebar.animate();
    else await harnessArtifacts.openKind('animation_editor');
   });
   add('Insert scene below',()=>insert(index+1));
   add('Duplicate scene',()=>insert(index+1,scenes(doc)[index]));
   for(const [label,d] of [['Move up',-1],['Move down',1]]){
    const b=add(label,async()=>{
     const rows=scenes(doc);
     const [source]=rows.splice(index,1);rows.splice(index+d,0,source);
     await changed(index+d);
    });
    b.disabled=!scenes(doc)[index+d];
   }
   const remove=add('Remove scene',async()=>{
    scenes(doc).splice(index,1);
    await changed(Math.max(0,index-1));
   });
   remove.disabled=scenes(doc).length<=1;
   anchor.closest('.film-scene').append(box);
   if(box.getBoundingClientRect().bottom>page.getBoundingClientRect().bottom)box.classList.add('up');
   box.addEventListener('keydown',e=>{
    const options=[...box.querySelectorAll('[role=menuitem]:enabled')],i=options.indexOf(e.target);
    if(e.key==='Escape'){e.preventDefault();e.stopPropagation();closeMenu();anchor.focus();}
    if(['ArrowUp','ArrowDown'].includes(e.key)){
     e.preventDefault();
     options[(i+(e.key==='ArrowDown'?1:-1)+options.length)%options.length].focus();
    }
   });
   box.onfocusout=e=>{if(!box.contains(e.relatedTarget))closeMenu();};
   box.firstChild.focus();
  }
  async function changed(index){
   selection.set(doc.id,index);touch();
   paint();
   article.querySelectorAll('.film-heading')[index]?.focus();
   await flush();
  }
  function insert(index,source){
   if(scenes(doc).length>=300)return toast('This script already has 300 scenes.');
   const value=source?structuredClone(source):{heading:'',action:'',dialogue:'',duration_s:6};
   value.id=crypto.randomUUID();
   scenes(doc).splice(index,0,value);
   return changed(index);
  }

  function block(value,label,placeholder,cls,onInput,index){
   const text=node('textarea','film-block '+cls);text.rows=1;
   text.placeholder=placeholder;text.value=value??'';
   text.setAttribute('aria-label',label);
   text.oninput=()=>{
    onInput(text.value);touch();
   };
   text.onfocus=()=>{if(index!==undefined)selection.set(doc.id,index);};
   text.onblur=()=>{void flush().catch(()=>{});};
   text.onkeydown=e=>{
    if(e.isComposing)return;
    if(e.key==='/'&&view==='script'&&index!==undefined&&text.selectionStart===text.value.length&&
       (!text.value||!/\s$/.test(text.value))&&!e.ctrlKey&&!e.metaKey&&!e.altKey){
     e.preventDefault();showMenu(text,index);
    }
    if(e.key==='Enter'&&text.classList.contains('film-heading')){
     e.preventDefault();
     text.closest('article')?.querySelector('.film-action')?.focus();
    }
    if(e.key==='Enter'&&cls==='film-title'){e.preventDefault();article.querySelector('.film-direction')?.focus();}
   };
   return text;
  }
  function property(scene,i,key,placeholder,cls=''){
   const field=key==='camera'?'framing':key;
   const text=block(scene[field]??scene[key],'Scene '+(i+1)+' '+key,placeholder,'film-'+key+' '+cls,value=>{scene[field]=value;},i);
   text.maxLength=limit[key];
   return text;
  }
  function duration(scene,i){
   const row=node('label','film-length');
   const input=node('input');
   input.type='number';input.min='.1';input.max='3600';input.step='.1';input.value=String(scene.duration_s||6);
   input.setAttribute('aria-label','Scene '+(i+1)+' duration in seconds');
   input.onfocus=()=>selection.set(doc.id,i);
   input.onchange=()=>{
    if(!input.value||!input.reportValidity()){input.value=String(scene.duration_s||6);return;}
    scene.duration_s=Number(input.value);
    summarize();touch();
    void flush().catch(()=>{});
   };
   row.append(input,node('span','','s'));return row;
  }
  function scriptScene(scene,i){
   const row=node('article','film-scene');
   const id=node('span','film-num',number(i));
   const controls=node('div','film-gutter');
   const grip=button('⠿','Scene '+(i+1)+' commands',()=>showMenu(grip,i));
   grip.title='Scene commands (/)';grip.setAttribute('aria-haspopup','menu');
   controls.append(id,grip);
   const head=node('div','film-scene-head');
   head.append(property(scene,i,'heading','Scene '+(i+1),'film-heading'),duration(scene,i));
   const lines=node('div','film-lines');
   lines.append(head,property(scene,i,'action','What happens here?'),property(scene,i,'dialogue','Dialogue'));
   const shotMeta=[scene.lens,scene.framing||scene.camera,scene.lighting].filter(Boolean).join(' · ');
   if(shotMeta){
    const jump=button(shotMeta,'Open shots for scene '+(i+1),()=>{selection.set(doc.id,i);switchView('shots');});
    jump.className='film-meta-btn';
    lines.append(jump);
   }
   const media=node('div','film-pair');media.dataset.filmTakes=scene.id||'';
   lines.append(media);
   row.append(controls,lines);
   row.addEventListener('focusin',()=>selection.set(doc.id,i));
   return row;
  }
  function frame(scene,i){
   const item=node('article','film-frame');
   const preview=node('div','film-preview');
   preview.dataset.filmTakes=scene.id||'';
   preview.setAttribute('aria-label','Framing guide for scene '+(i+1));
   preview.append(framingGuide(scene.framing||scene.camera||''),node('small','','Framing guide'));
   const head=node('div','film-scene-head');
   head.append(node('span','film-num',number(i)),node('strong','',scene.heading||'Scene '+(i+1)),duration(scene,i));
   item.append(preview,head,property(scene,i,'action','Scene action'),property(scene,i,'camera','Camera direction'));
   return item;
  }
  function shot(scene,i){
   const row=node('div','film-shot');
   const sceneName=button('','Go to scene '+(i+1),()=>{
    selection.set(doc.id,i);switchView('script');
    article.querySelectorAll('.film-heading')[i]?.focus();
   });
   sceneName.className='film-shot-name';
   const copy=node('span');
   copy.append(node('strong','',scene.heading||'Scene '+(i+1)),node('small','',scene.action||scene.dialogue||''));
   sceneName.append(node('span','film-num',number(i)),copy);
   const setup=node('div','film-setup');
   setup.append(property(scene,i,'camera','Camera'),property(scene,i,'lens','Lens'));
   row.append(sceneName,setup,property(scene,i,'lighting','Lighting'),duration(scene,i));
   return row;
  }
  function paint(){
   const rows=scenes(doc);
   root.dataset.filmView=view;
   undo.disabled=!doc.versions||doc.versions.length<2;
   const title=block(doc.title,'Film title','Untitled film','film-title',value=>{
    if(value.trim())doc.title=value.trim().replace(/\s+/g,' ');
   });
   title.maxLength=100;
   title.addEventListener('blur',()=>{title.value=doc.title;});
   const direction=block(doc.state.direction,'Film direction','Add direction for Producer…','film-direction',value=>{doc.state.direction=value;});
   direction.maxLength=1200;
   const intro=node('div','film-intro');
   summarize();
   intro.append(stats,title,direction);
   const list=node('section','film-'+view);
   if(view==='shots'){
    const labels=node('div','film-shot-labels');
    for(const text of ['Scene','Camera and lens','Lighting','Time'])labels.append(node('span','',text));
    list.append(labels);
   }
   rows.forEach((scene,i)=>list.append(({script:scriptScene,board:frame,shots:shot})[view](scene,i)));
   const add=button('+  Add scene','Add script scene',()=>insert(rows.length));
   add.className='film-add';add.disabled=rows.length>=300;
   article.replaceChildren(intro,list);
   if(view==='script')article.append(add);
   refreshTakes();
  }
  root.addEventListener('keydown',e=>{
   if(e.isComposing)return;
   if((e.ctrlKey||e.metaKey)&&e.key.toLowerCase()==='s'){
    e.preventDefault();e.stopPropagation();
    void flush().catch(()=>{});
   }
   if(e.altKey&&!e.ctrlKey&&!e.metaKey){
    const target={1:'script',2:'board',3:'shots'}[e.key];
    if(target){e.preventDefault();switchView(target);}
   }
  });
  switchView(view);
  return ()=>{disposed=true;views.delete(viewHandle);void flush().catch(()=>{});};
 }
 async function flush(id=null){
  for(const view of [...views])if(id?view.doc.id===id:eligible(view.doc))await view.flush();
 }
 return {mount,open,direct,current,recent,context,prepare,apply,inspect,signature,action,renderTarget,linkTake,completed,comparison,flush};
})();
