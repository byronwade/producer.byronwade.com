'use strict';
// Per-project persistent SQLite media library via media-library.
// Zero innerHTML. Raw filesystem paths stay strictly server-side behind grants and move keys.
const libraryAssist=(()=>{
 const KINDS=[['','All types'],['video','Video'],['audio','Audio'],['image','Image']];
 const STATUSES=[['','Any status'],['ok','OK'],['missing','Missing'],['changed','Changed'],['unreadable','Unreadable']];
 const SORTS=[['name','Name'],['date','Recorded'],['length','Length'],['size','Size'],['resolution','Resolution'],['rating','Rating'],['added','Added']];

 const formatBytes=bytes=>{
  const n=Number(bytes)||0;
  if(n<=0)return '0 B';
  if(n<1024)return Math.round(n)+' B';
  if(n<1024*1024)return (n/1024).toFixed(1)+' KB';
  if(n<1024*1024*1024)return (n/(1024*1024)).toFixed(1)+' MB';
  return (n/(1024*1024*1024)).toFixed(2)+' GB';
 };
 const formatDuration=sec=>{
  const n=Number(sec);
  if(!Number.isFinite(n)||n<=0)return '';
  const m=Math.floor(n/60),s=n%60;
  return m+':'+s.toFixed(1).padStart(4,'0');
 };
 const formatResolution=(w,h)=>{
  const width=Number(w)||0,height=Number(h)||0;
  return width>0&&height>0?width+'×'+height:'';
 };

 function cleanTextList(raw){
  const list=Array.isArray(raw)?raw:String(raw||'').split(',');
  return [...new Set(list.map(x=>String(x||'').trim()).filter(Boolean))];
 }

 function buildScanRequest(opts={}){
  const folders=Array.isArray(opts.folders)?opts.folders.map(f=>typeof f==='string'?f:f?.grant||'').filter(Boolean):[];
  const includeStudio=!!opts.includeStudio;
  if(!folders.length&&!includeStudio)throw Error('Choose a folder or enable Studio folders before scanning.');
  if(folders.length>16)throw Error('Scan up to 16 folders at a time.');
  const req={folders,include_studio:includeStudio};
  if(opts.threads!=null&&Number.isFinite(Number(opts.threads))){
   const t=Math.round(Number(opts.threads));
   if(t<1||t>16)throw Error('Scan threads must be between 1 and 16.');
   req.threads=t;
  }
  return req;
 }

 function buildQueryRequest(opts={}){
  const req={
   limit:Math.max(1,Math.min(500,Math.round(Number(opts.limit??100)))),
   offset:Math.max(0,Math.round(Number(opts.offset??0))),
   descending:!!opts.descending,
   overview:opts.overview!==false,
  };
  if(SORTS.some(([k])=>k===opts.sort))req.sort=opts.sort;
  if(opts.savedSearch){
   req.search=String(opts.savedSearch).trim();
   return req;
  }
  const q={};
  const text=String(opts.text||'').trim();
  if(text)q.text=text;
  if(['video','audio','image'].includes(opts.kind))q.kind=opts.kind;
  if(['ok','missing','changed','unreadable'].includes(opts.status))q.status=opts.status;
  if(opts.bin)q.bin=String(opts.bin).trim();
  const tags=cleanTextList(opts.tags);
  if(tags.length)q.tags=tags;
  if(opts.untagged)q.untagged=true;
  if(opts.minRating!=null&&Number(opts.minRating)>0)q.min_rating=Math.max(1,Math.min(5,Math.round(Number(opts.minRating))));
  if(Object.keys(q).length)req.query=q;
  return req;
 }

 function buildTagEdit(clipIds,tags,remove=false){
  const ids=(Array.isArray(clipIds)?clipIds:[clipIds]).map(Number).filter(n=>Number.isInteger(n)&&n>0);
  if(!ids.length)throw Error('Select a clip first.');
  const clean=cleanTextList(tags);
  if(!clean.length)throw Error('Type a tag name first.');
  return {do:remove?'untag':'tag',clips:ids,tags:clean};
 }

 function buildBinEdit(clipIds,bin,remove=false){
  const ids=(Array.isArray(clipIds)?clipIds:[clipIds]).map(Number).filter(n=>Number.isInteger(n)&&n>0);
  if(!ids.length)throw Error('Select a clip first.');
  const name=String(bin||'').trim();
  if(!name)throw Error('Type a bin name first.');
  return {do:remove?'remove_from_bin':'add_to_bin',clips:ids,bin:name};
 }

 function buildDescribeEdit(clipIds,opts={}){
  const ids=(Array.isArray(clipIds)?clipIds:[clipIds]).map(Number).filter(n=>Number.isInteger(n)&&n>0);
  if(!ids.length)throw Error('Select a clip first.');
  const out={do:'describe',clips:ids};
  if(opts.rating!=null){
   const r=Math.round(Number(opts.rating));
   if(!Number.isFinite(r)||r<0||r>5)throw Error('Rating must be between 0 and 5.');
   out.rating=r;
  }
  if(typeof opts.note==='string')out.note=opts.note;
  if(opts.fields&&typeof opts.fields==='object')out.fields=opts.fields;
  if(out.rating==null&&out.note==null&&!out.fields)throw Error('Choose a rating, note, or field to save.');
  return out;
 }

 function buildSaveSearchEdit(name,query={}){
  const label=String(name||'').trim();
  if(!label)throw Error('Type a name for this saved search.');
  return {do:'save_search',name:label,query};
 }

 function buildDeleteSearchEdit(name){
  const label=String(name||'').trim();
  if(!label)throw Error('Choose a saved search to remove.');
  return {do:'delete_search',name:label};
 }

 function buildNotDuplicatesEdit(clipIds,undo=false){
  const ids=[...new Set((Array.isArray(clipIds)?clipIds:[]).map(Number).filter(n=>Number.isInteger(n)&&n>0))];
  if(ids.length<2)throw Error('Select at least two clips.');
  return {do:undo?'maybe_duplicates':'not_duplicates',clips:ids};
 }

 function buildRelinkEdit(clipId,moveKey,media=null){
  const id=Number(clipId);
  if(!Number.isInteger(id)||id<=0)throw Error('Choose a missing clip first.');
  if(moveKey)return {do:'relink',clip:id,move_key:String(moveKey)};
  if(media?.grant)return {do:'relink',clip:id,media:{id:media.id,grant:media.grant,size:media.size??null,modified:media.modified||null}};
  throw Error('Choose a move suggestion to relink.');
 }

 function buildSimpleClipEdit(op,clipIds){
  if(!['accept_change','forget'].includes(op))throw Error('Unsupported clip action.');
  const ids=(Array.isArray(clipIds)?clipIds:[clipIds]).map(Number).filter(n=>Number.isInteger(n)&&n>0);
  if(!ids.length)throw Error('Select a clip first.');
  return {do:op,clips:ids};
 }

 const model={
  KINDS,
  STATUSES,
  SORTS,
  formatBytes,
  formatDuration,
  formatResolution,
  buildScanRequest,
  buildQueryRequest,
  buildTagEdit,
  buildBinEdit,
  buildDescribeEdit,
  buildSaveSearchEdit,
  buildDeleteSearchEdit,
  buildNotDuplicatesEdit,
  buildRelinkEdit,
  buildSimpleClipEdit,
 };

 let T=null,ui=null,session=null;
 const task=(b,key)=>{b.dataset.task=key;return b;};

 function install(shared,bridge){T=shared;ui=bridge;}

 function metricRow(k,v){
  const r=ui.el('div','library-metric');
  r.append(ui.el('small','',k),ui.el('strong','',String(v)));
  return r;
 }

 function statusBadge(clip){
  if(clip.missing)return ui.el('span','library-badge warn','Missing');
  if(clip.problem)return ui.el('span','library-badge warn','Unreadable');
  if(clip.changed)return ui.el('span','library-badge amber','Changed');
  return null;
 }

 function open(initialTab='browse'){
  if(!T||!ui)return;
  T.alone();
  const wrap=ui.body();wrap.classList.add('tool-sheet','library-sheet');
  const validTab=['browse','scan','dupes'].includes(initialTab)?initialTab:'browse';
  const s={
   wrap,
   tab:validTab,
   exists:false,
   revision:0,
   total:0,
   clips:[],
   overview:{kinds:{},tags:{},status:{},bins:[],searches:[]},
   selectedId:null,
   queryText:'',
   kind:'',
   status:'',
   sort:'name',
   descending:false,
   activeTag:'',
   activeBin:'',
   activeSearch:'',
   savingSearch:false,
   searchName:'',
   tagDraft:'',
   binDraft:'',
   noteDraft:'',
   noteForId:null,
   busy:false,
   busyLabel:'',
   err:'',
   folders:[],
   includeStudio:false,
   scanRes:null,
   checkRes:null,
   dupesQuick:true,
   dupesRes:null,
   undoAt:-1,
   drawn:'',
  };
  session=s;
  const cleanup=()=>{if(session===s)session=null;};

  const selectedClip=()=>s.clips.find(c=>c.id===s.selectedId)||null;

  const activeQueryObj=()=>{
   const req=buildQueryRequest({
    text:s.queryText,kind:s.kind,status:s.status,sort:s.sort,descending:s.descending,
    tags:s.activeTag?[s.activeTag]:[],bin:s.activeBin||null,
   });
   return req.query||{};
  };

  const hasFilters=()=>!!(s.queryText.trim()||s.kind||s.status||s.activeTag||s.activeBin||s.activeSearch);

  const loadQuery=async()=>{
   if(session!==s)return;
   s.busy=true;s.busyLabel='Loading library…';s.err='';draw();
   try{
    const req=buildQueryRequest({
     text:s.queryText,kind:s.kind,status:s.status,sort:s.sort,descending:s.descending,
     tags:s.activeTag?[s.activeTag]:[],bin:s.activeBin||null,savedSearch:s.activeSearch||null,
     overview:true,limit:200,
    });
    const res=await T.ask('library-query',req,T.who());
    if(session!==s)return;
    s.exists=!!res.exists;
    s.revision=Number(res.revision||0);
    s.total=Number(res.total||0);
    s.clips=Array.isArray(res.clips)?res.clips:[];
    s.overview=res.overview||{kinds:{},tags:{},status:{},bins:[],searches:[]};
    if(!s.clips.some(c=>c.id===s.selectedId)){
     s.selectedId=s.clips[0]?.id??null;
    }
    const sel=selectedClip();
    if(sel&&s.noteForId!==sel.id){s.noteDraft=sel.note||'';s.noteForId=sel.id;}
   }catch(e){
    if(session===s)s.err=String(e.message||e);
   }finally{
    if(session===s){s.busy=false;s.busyLabel='';draw();}
   }
  };

  const runEdit=async(changes,msg='')=>{
   if(!Array.isArray(changes)||!changes.length)return null;
   s.busy=true;s.busyLabel='Saving…';s.err='';draw();
   try{
    const res=await T.ask('library-edit',{changes,expected_revision:s.revision||undefined},T.who());
    if(session!==s)return null;
    s.revision=Number(res.revision??s.revision);
    if(msg)toast(msg);
    await loadQuery();
    return res;
   }catch(e){
    if(session===s){s.err=String(e.message||e);s.busy=false;s.busyLabel='';draw();}
    return null;
   }
  };

  const chooseFolder=async()=>{
   s.err='';
   try{
    const picked=await ui.chooseFolder();
    const f=picked?.folder;
    if(!f?.grant)return;
    if(!s.folders.some(x=>x.grant===f.grant)){
     s.folders=[...s.folders,{label:f.label||'Folder',grant:f.grant}];
     draw();
    }
   }catch(e){s.err=String(e.message||e);draw();}
  };

  const runScan=async()=>{
   let req;
   try{req=buildScanRequest({folders:s.folders,includeStudio:s.includeStudio});}
   catch(e){s.err=String(e.message||e);draw();return;}
   s.busy=true;s.busyLabel='Scanning folders…';s.err='';draw();
   try{
    const res=await T.ask('library-scan',req,T.who());
    if(session!==s)return;
    s.scanRes=res;s.exists=true;s.revision=Number(res.revision||0);s.total=Number(res.clips||s.total);
    toast('Scanned '+res.found+' file'+(res.found===1?'':'s')+' · '+res.added+' added');
    await loadQuery();
   }catch(e){
    if(session===s){s.err=String(e.message||e);s.busy=false;s.busyLabel='';draw();}
   }
  };

  const runCheck=async backup=>{
   s.busy=true;s.busyLabel=backup?'Checking and backing up…':'Checking library…';s.err='';draw();
   try{
    const res=await T.ask('library-check',{backup:!!backup},T.who());
    if(session!==s)return;
    s.checkRes=res;s.revision=Number(res.revision||s.revision);
    toast(backup?'Backup ready · '+res.clips+' clips checked':res.clips+' clips checked');
   }catch(e){
    if(session===s)s.err=String(e.message||e);
   }finally{
    if(session===s){s.busy=false;s.busyLabel='';draw();}
   }
  };

  const saveBackup=async()=>{
   const token=s.checkRes?.backup?.token;
   if(!token)return;
   s.err='';
   try{
    const res=await T.ask('library-backup-save',{token},T.who());
    if(res?.saved)toast('Saved library backup');
   }catch(e){s.err=String(e.message||e);draw();}
  };

  const runDupes=async()=>{
   s.busy=true;s.busyLabel='Looking for duplicates…';s.err='';draw();
   try{
    const res=await T.ask('library-duplicates',{quick:s.dupesQuick},T.who());
    if(session!==s)return;
    s.dupesRes=res;s.revision=Number(res.revision||s.revision);
    const g=res.groups?.length||0;
    toast(g?g+' duplicate group'+(g===1?'':'s')+' found':'No duplicate groups found');
   }catch(e){
    if(session===s)s.err=String(e.message||e);
   }finally{
    if(session===s){s.busy=false;s.busyLabel='';draw();}
   }
  };

  const stopActive=async()=>{
   try{await T.ask('library-stop',{},T.who());}catch(_){}
  };

  const addClipToMovie=async(clip,binOnly=false)=>{
   if(!clip||clip.missing)return;
   s.busy=true;s.busyLabel='Adding to movie…';s.err='';draw();
   try{
    const prep=await T.ask('library-prepare-import',{clip_ids:[clip.id]},T.who());
    const tickets=prep?.tickets||[];
    if(!tickets.length)throw Error('Refresh the library before adding this clip.');
    await ui.importTickets(tickets,{binOnly});
    s.undoAt=ui.revision();
    toast(binOnly?'Added to movie bin · Ctrl+Z to undo':'Added to timeline · Ctrl+Z to undo');
   }catch(e){
    if(session===s)s.err=String(e.message||e);
   }finally{
    if(session===s){s.busy=false;s.busyLabel='';draw();}
   }
  };

  const draw=()=>{
   if(!wrap.isConnected){cleanup();return;}
   const sel=selectedClip();
   const sig=JSON.stringify([
    s.tab,s.exists,s.revision,s.total,s.clips.map(c=>[c.id,c.rating,c.missing,c.changed,c.tags?.length]),
    s.selectedId,s.kind,s.status,s.sort,s.descending,s.activeTag,s.activeBin,s.activeSearch,
    s.savingSearch,s.busy,s.busyLabel,s.err,s.folders.map(f=>f.label),s.includeStudio,
    s.scanRes?.revision,s.scanRes?.possible_moves?.length,s.checkRes?.backup?.sha256,
    s.checkRes?.clips,s.dupesQuick,s.dupesRes?.groups?.length,s.dupesRes?.unsure?.length,
    s.undoAt===ui.revision(),Object.keys(s.overview?.tags||{}).length,
    (s.overview?.bins||[]).length,(s.overview?.searches||[]).length,
   ]);
   if(s.drawn===sig)return;
   const held=wrap.contains(document.activeElement)?document.activeElement:null;
   const key=held?.dataset.task,first=!s.drawn;
   s.drawn=sig;wrap.replaceChildren();

   // Header count + revision pill.
   const headBar=ui.el('div','library-headbar');
   headBar.append(
    ui.el('strong','',s.exists?(s.total+' clip'+(s.total===1?'':'s')):'Not scanned yet'),
    ui.el('span','library-badge'+(s.exists?' ok':''),s.exists?('rev '+s.revision):'Empty'),
   );
   wrap.append(headBar);

   // 3-tab switcher.
   const modes=ui.el('div','movie-segments library-modes');
   const bBtn=task(ui.btn('Browse tab',null,()=>{s.tab='browse';s.err='';draw();},'Browse'),'lib-tab-browse');
   const sBtn=task(ui.btn('Scan tab',null,()=>{s.tab='scan';s.err='';draw();},'Scan'),'lib-tab-scan');
   const dBtn=task(ui.btn('Duplicates tab',null,()=>{s.tab='dupes';s.err='';draw();},'Duplicates'),'lib-tab-dupes');
   ui.attr(bBtn,'aria-pressed',s.tab==='browse');
   ui.attr(sBtn,'aria-pressed',s.tab==='scan');
   ui.attr(dBtn,'aria-pressed',s.tab==='dupes');
   modes.append(bBtn,sBtn,dBtn);
   wrap.append(modes);

   if(s.busy){
    const busyBox=ui.el('div','library-busy');
    const lbl=ui.el('span','',s.busyLabel||'Working…');ui.attr(lbl,'role','status');
    busyBox.append(lbl);
    if(s.tab==='scan'||s.tab==='dupes'){
     busyBox.append(task(ui.btn('Cancel operation','close',stopActive,'Cancel','library-chip'),'lib-stop'));
    }
    wrap.append(busyBox);
   }

   if(s.err){
    const p=ui.el('p','tool-line strong library-err',s.err);ui.attr(p,'role','status');
    wrap.append(p);
   }

   if(s.tab==='browse'){
    if(!s.exists&&!s.busy){
     const empty=ui.el('div','library-card');
     empty.append(
      ui.el('strong','','No media catalog yet'),
      ui.el('p','muted small','Scan a folder to browse, tag, search, and find duplicate clips without moving any originals.'),
      ui.row(task(ui.btn('Go to Scan tab','search',()=>{s.tab='scan';draw();},'Scan a folder','commit'),'lib-go-scan')),
     );
     wrap.append(empty);
     return;
    }

    const searchRow=ui.el('div','library-search-row');
    const qIn=task(ui.el('input'),'lib-search');
    qIn.type='search';qIn.placeholder='Search clips, tags, notes…';qIn.value=s.queryText;
    qIn.oninput=()=>{s.queryText=qIn.value;s.activeSearch='';};
    qIn.onkeydown=e=>{if(e.key==='Enter'){e.preventDefault();void loadQuery();}};
    const goSearch=task(ui.btn('Search library','search',()=>{s.activeSearch='';void loadQuery();},'Find','library-chip'),'lib-search-go');
    searchRow.append(qIn,goSearch);
    wrap.append(searchRow);

    const fGrid=ui.el('div','library-filters');
    fGrid.append(
     task(ui.choice('Media type',KINDS,s.kind,v=>{s.kind=v;s.activeSearch='';void loadQuery();}),'lib-kind'),
     task(ui.choice('Clip status',STATUSES,s.status,v=>{s.status=v;s.activeSearch='';void loadQuery();}),'lib-status'),
     task(ui.choice('Sort order',SORTS,s.sort,v=>{s.sort=v;void loadQuery();}),'lib-sort'),
    );
    wrap.append(fGrid);

    const filterActs=ui.el('div','library-chips');
    const saveBtn=task(ui.btn('Save current search','mark',()=>{s.savingSearch=!s.savingSearch;draw();},'+ Save search','library-chip'),'lib-save-search');
    filterActs.append(saveBtn);
    if(hasFilters()){
     filterActs.append(task(ui.btn('Clear filters','close',()=>{
      s.queryText='';s.kind='';s.status='';s.activeTag='';s.activeBin='';s.activeSearch='';void loadQuery();
     },'Clear','library-chip'),'lib-clear-filters'));
    }
    wrap.append(filterActs);

    if(s.savingSearch){
     const svRow=ui.el('div','library-inline-row');
     const nIn=task(ui.el('input'),'lib-search-name');
     nIn.type='text';nIn.placeholder='Saved search name';nIn.value=s.searchName;
     nIn.oninput=()=>{s.searchName=nIn.value;};
     svRow.append(
      nIn,
      task(ui.btn('Save search','check',async()=>{
       try{
        const ed=buildSaveSearchEdit(s.searchName,activeQueryObj());
        const ok=await runEdit([ed],'Saved search');
        if(ok){s.searchName='';s.savingSearch=false;draw();}
       }catch(e){s.err=String(e.message||e);draw();}
      },'Save','commit library-chip'),'lib-search-save-go'),
     );
     wrap.append(svRow);
    }

    // Overview chips: saved searches, bins, tags.
    const searches=s.overview?.searches||[];
    if(searches.length){
     const rowEl=ui.el('div','library-chips');
     searches.forEach((sv,idx)=>{
      const chip=task(ui.btn('Run saved search '+sv.name,null,()=>{
       s.activeSearch=s.activeSearch===sv.name?'':sv.name;
       s.queryText='';s.kind='';s.status='';s.activeTag='';s.activeBin='';
       void loadQuery();
      },sv.name,'library-chip'+(s.activeSearch===sv.name?' active':'')),'lib-saved-'+idx);
      rowEl.append(chip);
     });
     wrap.append(rowEl);
    }

    const bins=s.overview?.bins||[];
    if(bins.length){
     const rowEl=ui.el('div','library-chips');
     bins.slice(0,10).forEach((b,idx)=>{
      const name=b.bin||b.name||'';
      const chip=task(ui.btn('Filter bin '+name,null,()=>{
       s.activeBin=s.activeBin===name?'':name;s.activeSearch='';void loadQuery();
      },name+' ('+(b.clips||0)+')','library-chip'+(s.activeBin===name?' active':'')),'lib-bin-chip-'+idx);
      rowEl.append(chip);
     });
     wrap.append(rowEl);
    }

    const tags=Object.entries(s.overview?.tags||{});
    if(tags.length){
     const rowEl=ui.el('div','library-chips');
     tags.slice(0,12).forEach(([t,count],idx)=>{
      const chip=task(ui.btn('Filter tag '+t,null,()=>{
       s.activeTag=s.activeTag===t?'':t;s.activeSearch='';void loadQuery();
      },'#'+t+' ('+count+')','library-chip'+(s.activeTag===t?' active':'')),'lib-tag-chip-'+idx);
      rowEl.append(chip);
     });
     wrap.append(rowEl);
    }

    // Clip list.
    const list=ui.el('div','library-list');
    if(!s.clips.length){
     list.append(ui.el('p','muted small library-empty','No clips match these filters.'));
    }else{
     s.clips.forEach((c,idx)=>{
      const item=task(ui.el('button','library-item'+(c.id===s.selectedId?' active':'')),'lib-clip-'+idx);
      item.type='button';
      ui.attr(item,'aria-pressed',c.id===s.selectedId);
      item.onclick=()=>{s.selectedId=c.id;s.noteDraft=c.note||'';s.noteForId=c.id;draw();};
      const top=ui.el('div','library-item-top');
      top.append(ui.el('strong','',c.name||'Clip'));
      const sb=statusBadge(c);
      if(sb)top.append(sb);
      else if(c.rating>0)top.append(ui.el('span','library-badge','★'.repeat(c.rating)));
      const meta=[formatDuration(c.seconds),formatResolution(c.width,c.height),formatBytes(c.size)].filter(Boolean).join(' · ');
      item.append(top);
      if(c.folder_hint||meta)item.append(ui.el('small','library-item-meta',[c.folder_hint,meta].filter(Boolean).join(' · ')));
      if(c.tags?.length){
       const tg=ui.el('div','library-item-tags');
       c.tags.slice(0,4).forEach(t=>tg.append(ui.el('span','library-mini-tag','#'+t)));
       item.append(tg);
      }
      list.append(item);
     });
    }
    wrap.append(list);

    // Selected clip inspector card.
    if(sel){
     const card=ui.el('div','library-card');
     const head=ui.el('div','library-card-head');
     head.append(ui.el('strong','',sel.name||'Clip'));
     const sb=statusBadge(sel);
     if(sb)head.append(sb);
     card.append(head);

     const actRow=ui.row(
      task(ui.btn('Add clip to timeline','add',()=>addClipToMovie(sel,false),'Add to timeline','commit'),'lib-add-timeline'),
      task(ui.btn('Add clip to movie bin','media',()=>addClipToMovie(sel,true),'Add to bin'),'lib-add-bin'),
     );
     if(sel.missing)actRow.querySelectorAll('button').forEach(b=>{b.disabled=true;});
     if(s.undoAt===ui.revision())actRow.append(task(ui.btn('Undo','back',()=>{ui.undo();draw();},'Undo'),'lib-undo'));
     card.append(actRow);

     // Rating row.
     const rRow=ui.el('div','library-rate-row');
     rRow.append(ui.el('small','','Rating'));
     for(let r=1;r<=5;r++){
      const rb=task(ui.btn('Rate '+r+' star'+(r===1?'':'s'),null,()=>runEdit([buildDescribeEdit(sel.id,{rating:r})],'Rated '+r+'/5'),sel.rating>=r?'★':'☆','library-star'+(sel.rating>=r?' on':'')),'lib-rate-'+r);
      rRow.append(rb);
     }
     if(sel.rating>0){
      rRow.append(task(ui.btn('Clear rating',null,()=>runEdit([buildDescribeEdit(sel.id,{rating:0})],'Cleared rating'),'Clear','library-chip'),'lib-rate-0'));
     }
     card.append(rRow);

     // Tagging row.
     const tRow=ui.el('div','library-inline-row');
     const tIn=task(ui.el('input'),'lib-tag-input');
     tIn.type='text';tIn.placeholder='Add tag…';tIn.value=s.tagDraft;
     tIn.oninput=()=>{s.tagDraft=tIn.value;};
     tIn.onkeydown=e=>{
      if(e.key==='Enter'){
       e.preventDefault();
       try{const ed=buildTagEdit(sel.id,s.tagDraft,false);s.tagDraft='';void runEdit([ed],'Tagged clip');}
       catch(err){s.err=String(err.message||err);draw();}
      }
     };
     tRow.append(
      tIn,
      task(ui.btn('Add tag','add',()=>{
       try{const ed=buildTagEdit(sel.id,s.tagDraft,false);s.tagDraft='';void runEdit([ed],'Tagged clip');}
       catch(err){s.err=String(err.message||err);draw();}
      },'Add','library-chip'),'lib-tag-add'),
     );
     card.append(tRow);

     if(sel.tags?.length){
      const tc=ui.el('div','library-chips');
      sel.tags.forEach(t=>{
       tc.append(ui.btn('Remove tag '+t,'close',()=>runEdit([buildTagEdit(sel.id,[t],true)],'Removed tag #'+t),'#'+t,'library-chip'));
      });
      card.append(tc);
     }

     // Bin assignment row.
     const bRow=ui.el('div','library-inline-row');
     const bIn=task(ui.el('input'),'lib-bin-input');
     bIn.type='text';bIn.placeholder='Bin path (e.g. Selects/Day 1)';bIn.value=s.binDraft;
     bIn.oninput=()=>{s.binDraft=bIn.value;};
     bRow.append(
      bIn,
      task(ui.btn('File clip in bin','add',()=>{
       try{const ed=buildBinEdit(sel.id,s.binDraft,false);s.binDraft='';void runEdit([ed],'Added to bin');}
       catch(err){s.err=String(err.message||err);draw();}
      },'File','library-chip'),'lib-bin-assign'),
     );
     card.append(bRow);

     // Note & recovery actions.
     const more=ui.el('details','tool-more');more.append(ui.el('summary','','Note & status'));
     const nTa=task(ui.el('textarea'),'lib-note-input');
     nTa.rows=2;nTa.placeholder='Clip note…';nTa.value=s.noteDraft;
     nTa.oninput=()=>{s.noteDraft=nTa.value;};
     more.append(nTa,ui.row(task(ui.btn('Save note','check',()=>runEdit([buildDescribeEdit(sel.id,{note:s.noteDraft})],'Saved note'),'Save note','library-chip'),'lib-note-save')));
     if(sel.changed){
      more.append(ui.row(task(ui.btn('Accept file change','check',()=>runEdit([buildSimpleClipEdit('accept_change',sel.id)],'Accepted file change'),'Accept change','library-chip'),'lib-accept-change')));
     }
     if(sel.missing){
      more.append(ui.row(task(ui.btn('Forget missing clip','close',()=>runEdit([buildSimpleClipEdit('forget',sel.id)],'Removed missing entry'),'Forget missing','library-chip'),'lib-forget')));
     }
     card.append(more);
     wrap.append(card);
    }
   }else if(s.tab==='scan'){
    const form=ui.el('div','library-card');
    form.append(ui.el('strong','','Scan folders'));
    const fActs=ui.row(task(ui.btn('Choose folder to scan','media',chooseFolder,'Choose folder…'),'lib-choose-folder'));
    form.append(fActs);
    if(s.folders.length){
     const fChips=ui.el('div','library-chips');
     s.folders.forEach((f,idx)=>{
      const chip=ui.btn('Remove folder '+f.label,'close',()=>{
       s.folders=s.folders.filter((_,i)=>i!==idx);draw();
      },f.label,'library-chip');
      fChips.append(chip);
     });
     form.append(fChips);
    }
    const stLbl=ui.el('label','tool-place'),stCb=task(ui.el('input'),'lib-include-studio');
    stCb.type='checkbox';stCb.checked=s.includeStudio;stCb.onchange=()=>{s.includeStudio=stCb.checked;draw();};
    stLbl.append(stCb,ui.el('span','','Include Studio folders'));
    form.append(stLbl);
    const goScan=task(ui.btn('Scan folders','search',runScan,'Scan folders','commit'),'lib-scan-run');
    goScan.disabled=s.busy||(!s.folders.length&&!s.includeStudio);
    form.append(ui.row(goScan));
    wrap.append(form);

    if(s.scanRes){
     const r=s.scanRes;
     const card=ui.el('div','library-card');
     card.append(ui.el('strong','','Last scan'));
     const metrics=ui.el('div','library-metrics');
     metrics.append(metricRow('Found',r.found),metricRow('Added',r.added),metricRow('Moved',r.moved),metricRow('Changed',r.changed),metricRow('Missing',r.missing),metricRow('Total',r.clips));
     card.append(metrics);
     if(r.possible_moves?.length){
      card.append(ui.el('small','muted','Possible moved files'));
      r.possible_moves.forEach((m,idx)=>{
       const mr=ui.el('div','library-move-row');
       mr.append(
        ui.el('span','',m.was_name+' → '+m.file_name),
        task(ui.btn('Relink '+m.file_name,'check',async()=>{
         await runEdit([buildRelinkEdit(m.clip,m.move_key)],'Relinked '+m.file_name);
        },'Relink','library-chip'),'lib-relink-'+idx),
       );
       card.append(mr);
      });
     }
     wrap.append(card);
    }

    const health=ui.el('div','library-card');
    health.append(ui.el('strong','','Health & backup'));
    const hRow=ui.row(
     task(ui.btn('Check library health','check',()=>runCheck(false),'Check library'),'lib-check-run'),
     task(ui.btn('Check and back up library','export',()=>runCheck(true),'Check & back up'),'lib-backup-run'),
    );
    hRow.querySelectorAll('button').forEach(b=>{b.disabled=s.busy||!s.exists;});
    health.append(hRow);
    if(s.checkRes){
     const c=s.checkRes;
     const hm=ui.el('div','library-metrics');
     hm.append(metricRow('Clips',c.clips),metricRow('Missing',c.missing),metricRow('Changed',c.changed),metricRow('Revision',c.revision));
     health.append(hm);
     if(c.backup?.token){
      health.append(ui.row(task(ui.btn('Save backup copy','export',saveBackup,'Save backup… ('+formatBytes(c.backup.bytes)+')','commit'),'lib-backup-save')));
     }
    }
    wrap.append(health);
   }else{
    // Duplicates tab.
    const form=ui.el('div','library-card');
    form.append(
     ui.el('strong','','Find duplicates'),
     ui.el('p','muted small','No automatic original is chosen — compare format, duration, and size before removing anything.'),
    );
    const qLbl=ui.el('label','tool-place'),qCb=task(ui.el('input'),'lib-dupes-quick');
    qCb.type='checkbox';qCb.checked=s.dupesQuick;qCb.onchange=()=>{s.dupesQuick=qCb.checked;draw();};
    qLbl.append(qCb,ui.el('span','','Quick (sound-first)'));
    form.append(qLbl);
    const goD=task(ui.btn('Find duplicate clips','search',runDupes,'Find duplicates','commit'),'lib-dupes-run');
    goD.disabled=s.busy||!s.exists;
    form.append(ui.row(goD));
    wrap.append(form);

    if(s.dupesRes){
     const dr=s.dupesRes;
     const sum=ui.el('div','library-card');
     sum.append(ui.el('strong','','Duplicate summary'));
     const dm=ui.el('div','library-metrics');
     dm.append(
      metricRow('Clips checked',dr.clips),
      metricRow('Exact & near groups',dr.groups?.length||0),
      metricRow('Versions & unsure',dr.unsure?.length||0),
      metricRow('Skipped',dr.skipped?.length||0),
     );
     sum.append(dm);
     wrap.append(sum);

     (dr.groups||[]).forEach((g,idx)=>{
      const card=ui.el('div','library-card');
      const head=ui.el('div','library-card-head');
      const exact=g.kind==='exact';
      head.append(
       ui.el('strong','',exact?'Exact copy':('Near match · '+Math.round((Number(g.score)||0)*100)+'%')),
       ui.el('span','library-badge '+(exact?'ok':'amber'),exact?'Exact':'Near'),
      );
      card.append(head);
      if(g.reason)card.append(ui.el('p','muted small',g.reason));
      const ids=[];
      (g.others||[]).forEach(o=>{
       if(Number.isInteger(o.id))ids.push(o.id);
       const mr=ui.el('div','library-dupe-member');
       const top=ui.el('strong','',o.name||'Clip');
       const meta=[o.folder_hint,o.format,formatDuration(o.seconds),formatBytes(o.size)].filter(Boolean).join(' · ');
       mr.append(top);
       if(meta)mr.append(ui.el('small','library-item-meta',meta));
       card.append(mr);
      });
      if(ids.length>=2){
       card.append(ui.row(task(ui.btn('Mark not duplicates','check',async()=>{
        const ok=await runEdit([buildNotDuplicatesEdit(ids,false)],'Marked not duplicates');
        if(ok)await runDupes();
       },'Not duplicates','library-chip'),'lib-not-dupes-'+idx)));
      }
      wrap.append(card);
     });

     if(dr.unsure?.length){
      const uc=ui.el('div','library-card');
      uc.append(ui.el('strong','','Versions & unsure'));
      dr.unsure.slice(0,12).forEach(u=>{
       const names=(u.clips||[]).map(x=>typeof x==='string'?x:x.name).filter(Boolean).join(' ↔ ');
       const rowEl=ui.el('div','library-dupe-member');
       rowEl.append(ui.el('strong','',names||'Pair'));
       if(u.reason)rowEl.append(ui.el('small','library-item-meta',u.reason));
       uc.append(rowEl);
      });
      wrap.append(uc);
     }
    }
   }

   if(held)((key&&wrap.querySelector('[data-task="'+key+'"]'))||wrap.querySelector('button:not([hidden]):not(:disabled)'))?.focus({preventScroll:true});
   else if(first)wrap.parentElement.scrollTop=0;
  };

  s.draw=draw;
  ui.panel('library-assist','Media library',wrap,cleanup);
  draw();
  void loadQuery();
 }

 const draw=()=>{session?.draw?.();};
 const edited=()=>{session?.draw?.();};
 const reset=()=>{session=null;};
 const keys=()=>false;

 return {install,open,draw,edited,reset,keys,model};
})();
if(typeof module!=='undefined'&&module.exports)module.exports=libraryAssist;
