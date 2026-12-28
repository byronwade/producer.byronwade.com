'use strict';
// Verified editorial timeline interchange (OTIO, EDL, FCP7 XML, FCPXML) via media-interchange.
// Zero innerHTML. All filesystem paths are sealed with DPAPI grants on the backend.
const interchangeAssist=(()=>{
 const FORMATS=[
  ['otio','OTIO','.otio','OpenTimelineIO JSON · Best fidelity; keeps tracks, speeds, transitions and markers.'],
  ['fcpxml','FCPXML','.fcpxml','Final Cut Pro XML · Keeps uneven transitions, rates, links and markers.'],
  ['fcp7','FCP7 XML','.xml','Premiere / Resolve XML · Centered transitions, tracks, links and markers.'],
  ['edl','EDL','.edl','CMX3600 EDL · Single video track & up to 4 audio; no embedded frame rate or markers.'],
 ];
 const EDL_RATES=[
  ['','Choose rate…'],
  ['23.976','23.976 fps'],
  ['24','24 fps'],
  ['25','25 fps'],
  ['29.97','29.97 fps'],
  ['30','30 fps'],
  ['48','48 fps'],
  ['50','50 fps'],
  ['59.94','59.94 fps'],
  ['60','60 fps'],
 ];
 const DROP_RATES=new Set(['30000/1001','60000/1001']);
 const ACTIONS=[['kept','Kept'],['simplified','Simplified'],['dropped','Dropped'],['note','Notes']];

 function formatBytes(bytes){
  const n=Number(bytes||0);
  if(n>=1e6)return (n/1e6).toFixed(2)+' MB';
  if(n>=1e3)return Math.round(n/1e3)+' KB';
  return n+' B';
 }

 function formatStep(step){
  if(step==='read')return 'Read';
  if(step==='write')return 'Write';
  return 'Studio';
 }

 function sanitizeMovieForExport(data){
  if(!data||data.format!=='producer.movie/1')throw Error('Open a Studio movie first.');
  const copy=structuredClone(data);
  if(Array.isArray(copy.assets)){
   copy.assets=copy.assets.map(a=>{
    const clean={...a};
    for(const k of ['path','thumb','peaks','url','poster'])delete clean[k];
    return clean;
   });
  }
  return copy;
 }

 function buildExportRequest(data,opts={}){
  const format=String(opts.format||'otio').toLowerCase();
  if(!FORMATS.some(f=>f[0]===format))throw Error('Choose otio, fcpxml, fcp7 or edl.');
  const movie=sanitizeMovieForExport(data);
  const req={movie,format,verify:opts.verify!==false};
  if(DROP_RATES.has(String(movie.rate||''))&&typeof opts.dropFrame==='boolean'){
   req.drop_frame=opts.dropFrame;
  }
  const st=String(opts.startTimecode||'').trim();
  if(st)req.start_timecode=st;
  return req;
 }

 function buildImportRequest(timeline,opts={}){
  const grant=String(timeline?.grant||'').trim();
  const ext=String(timeline?.ext||'').toLowerCase();
  if(!grant)throw Error('Choose a timeline file first.');
  const req={timeline_grant:grant,search_takes:!!opts.searchTakes};
  if(ext==='edl'){
   const r=Number(opts.rate);
   if(!Number.isFinite(r)||r<=0)throw Error('Choose the EDL frame rate before importing.');
   req.rate=r;
  }else if(opts.rate){
   const r=Number(opts.rate);
   if(Number.isFinite(r)&&r>0)req.rate=r;
  }
  const st=String(opts.startTimecode||'').trim();
  if(st)req.start_timecode=st;
  const seq=String(opts.sequence||'').trim();
  if(seq)req.sequence=seq;
  if(opts.searchFolderGrant)req.search_folder=String(opts.searchFolderGrant);
  return req;
 }

 function buildConvertRequest(timeline,targetFormat,opts={}){
  const fmt=String(targetFormat||'').toLowerCase();
  if(!FORMATS.some(f=>f[0]===fmt))throw Error('Choose otio, fcpxml, fcp7 or edl.');
  const base=buildImportRequest(timeline,opts);
  return {...base,format:fmt,verify:opts.verify!==false};
 }

 function summarizeCounts(counts){
  const c=counts||{};
  return {
   kept:Number(c.kept||0),
   simplified:Number(c.simplified||0),
   dropped:Number(c.dropped||0),
   note:Number(c.note||0),
  };
 }

 function filterReport(report,actionFilter){
  const list=Array.isArray(report)?report:[];
  if(!actionFilter)return list;
  return list.filter(e=>e?.action===actionFilter);
 }

 const model={
  FORMATS,
  EDL_RATES,
  DROP_RATES,
  ACTIONS,
  formatBytes,
  formatStep,
  sanitizeMovieForExport,
  buildExportRequest,
  buildImportRequest,
  buildConvertRequest,
  summarizeCounts,
  filterReport,
 };

 let T=null,ui=null,session=null;
 const task=(b,key)=>{b.dataset.task=key;return b;};

 function install(shared,bridge){T=shared;ui=bridge;}

 function metricRow(k,v){
  const r=ui.el('div','interchange-metric');
  r.append(ui.el('small','',k),ui.el('strong','',String(v)));
  return r;
 }

 function renderVerifiedBadge(rt){
  if(!rt)return null;
  if(rt.ok){
   const b=ui.el('span','interchange-badge ok','Verified');
   ui.attr(b,'title','Read back '+rt.read_clips+'/'+rt.expected_clips+' clips · '+rt.rate);
   return b;
  }
  const b=ui.el('span','interchange-badge warn','Check failed');
  if(rt.message)ui.attr(b,'title',String(rt.message));
  return b;
 }

 function renderReportBlock(counts,report,activeFilter,onFilter,prefix){
  const box=ui.el('div','interchange-report-wrap');
  const sum=summarizeCounts(counts);
  const pills=ui.el('div','interchange-pills');
  for(const [key,label] of ACTIONS){
   const n=sum[key];
   const active=activeFilter===key;
   const b=task(ui.btn(label+' ('+n+')',null,()=>onFilter(active?'':key),label+' '+n,'interchange-pill '+key+(active?' active':'')),prefix+'-filter-'+key);
   ui.attr(b,'aria-pressed',active);
   pills.append(b);
  }
  box.append(pills);

  const items=filterReport(report,activeFilter);
  const list=ui.el('div','interchange-report');
  if(!items.length){
   list.append(ui.el('p','muted interchange-empty',activeFilter?'No items in this category.':'No losses or notes reported.'));
  }else{
   for(const e of items.slice(0,120)){
    const row=ui.el('div','interchange-row');
    const head=ui.el('div','interchange-row-head');
    head.append(
     ui.el('span','interchange-tag '+e.action,e.action),
     ui.el('span','interchange-step',formatStep(e.step)),
    );
    if(e.count>1)head.append(ui.el('span','interchange-count','×'+e.count));
    row.append(head,ui.el('p','interchange-what',String(e.what||'')));
    const meta=[e.clip,e.timecode].filter(Boolean).join(' · ');
    if(meta)row.append(ui.el('small','interchange-meta',meta));
    list.append(row);
   }
  }
  box.append(list);
  return box;
 }

 function open(initialTab='export',initialTimeline=null){
  if(!T||!ui)return;
  T.alone();

  const wrap=ui.body();wrap.classList.add('tool-sheet','interchange-sheet');
  const s={
   wrap,
   tab:initialTab==='import'?'import':'export',
   exportFormat:'otio',
   exportStart:'',
   exportDrop:false,
   exportVerify:true,
   exportBusy:false,
   exportErr:'',
   exportRes:null,
   exportFilter:'',
   timeline:initialTimeline||null,
   edlRate:'',
   importStart:'',
   importSeq:'',
   searchFolder:null,
   searchTakes:false,
   convertFormat:'fcpxml',
   convertVerify:true,
   importBusy:false,
   convertBusy:false,
   importErr:'',
   importRes:null,
   importFilter:'',
   relinkMatched:true,
   convertRes:null,
   convertFilter:'',
   saveMsg:'',
   drawn:'',
  };
  session=s;
  const cleanup=()=>{if(session===s)session=null;};

  const chooseTimeline=async()=>{
   s.importErr='';s.saveMsg='';
   try{
    const res=await ui.chooseTimeline();
    if(res?.timeline){
     s.timeline=res.timeline;
     s.importRes=null;s.convertRes=null;s.importFilter='';s.convertFilter='';
     if(s.timeline.ext==='edl'&&!s.edlRate)s.edlRate='';
     draw();
    }
   }catch(e){s.importErr=String(e.message||e);draw();}
  };

  const chooseFolder=async()=>{
   s.importErr='';
   try{
    const res=await ui.chooseFolder();
    if(res?.folder){s.searchFolder=res.folder;draw();}
   }catch(e){s.importErr=String(e.message||e);draw();}
  };

  const runExport=async()=>{
   s.exportBusy=true;s.exportErr='';s.saveMsg='';draw();
   try{
    const req=buildExportRequest(ui.data(),{
     format:s.exportFormat,
     startTimecode:s.exportStart,
     dropFrame:DROP_RATES.has(String(ui.data()?.rate||''))?s.exportDrop:undefined,
     verify:s.exportVerify,
    });
    s.exportRes=await T.ask('interchange-export',req,T.who());
    s.exportFilter='';
   }catch(e){
    s.exportErr=String(e.message||e);
   }finally{
    if(session===s){s.exportBusy=false;draw();}
   }
  };

  const saveStaged=async(saveToken,label)=>{
   if(!saveToken)return;
   s.saveMsg='';
   try{
    const res=await T.ask('interchange-save',{save_token:saveToken},T.who());
    if(res?.saved){s.saveMsg='Saved '+label;toast('Saved '+label);draw();}
   }catch(e){
    if(s.tab==='export')s.exportErr=String(e.message||e);else s.importErr=String(e.message||e);
    draw();
   }
  };

  const runImport=async()=>{
   s.importBusy=true;s.importErr='';s.saveMsg='';draw();
   try{
    const req=buildImportRequest(s.timeline,{
     rate:s.edlRate,
     startTimecode:s.importStart,
     sequence:s.importSeq,
     searchFolderGrant:s.searchFolder?.grant||'',
     searchTakes:s.searchTakes,
    });
    s.importRes=await T.ask('interchange-import',req,T.who());
    s.importFilter='';
    s.relinkMatched=(s.importRes?.relink_matches?.length||0)>0;
   }catch(e){
    s.importErr=String(e.message||e);
   }finally{
    if(session===s){s.importBusy=false;draw();}
   }
  };

  const runConvert=async()=>{
   s.convertBusy=true;s.importErr='';s.saveMsg='';draw();
   try{
    const req=buildConvertRequest(s.timeline,s.convertFormat,{
     rate:s.edlRate,
     startTimecode:s.importStart,
     sequence:s.importSeq,
     searchFolderGrant:s.searchFolder?.grant||'',
     searchTakes:s.searchTakes,
     verify:s.convertVerify,
    });
    s.convertRes=await T.ask('interchange-convert',req,T.who());
    s.convertFilter='';
   }catch(e){
    s.importErr=String(e.message||e);
   }finally{
    if(session===s){s.convertBusy=false;draw();}
   }
  };

  const openImported=async()=>{
   if(!s.importRes?.movie)return;
   s.importErr='';
   try{
    const matches=s.relinkMatched?(s.importRes.relink_matches||[]):[];
    await ui.openImportedMovie(s.importRes.movie,matches);
    toast('Opened imported timeline'+(matches.length?' · '+matches.length+' relinked':''));
   }catch(e){
    s.importErr=String(e.message||e);draw();
   }
  };

  const draw=()=>{
   if(!wrap.isConnected){cleanup();return;}
   const data=ui.data();
   const sig=JSON.stringify([
    s.tab,s.exportFormat,s.exportDrop,s.exportVerify,s.exportBusy,s.exportErr,s.exportFilter,
    s.exportRes?.sha256,s.timeline?.label,s.timeline?.ext,s.edlRate,s.searchFolder?.label,
    s.searchTakes,s.convertFormat,s.convertVerify,s.importBusy,s.convertBusy,s.importErr,
    s.importFilter,s.relinkMatched,s.importRes?.timeline?.clips,s.importRes?.media?.length,
    s.convertFilter,s.convertRes?.sha256,s.saveMsg,data?.clips?.length,data?.rate,
   ]);
   if(s.drawn===sig)return;
   const held=wrap.contains(document.activeElement)?document.activeElement:null;
   const key=held?.dataset.task,first=!s.drawn;
   s.drawn=sig;wrap.replaceChildren();

   const modes=ui.el('div','movie-segments interchange-modes');
   const eBtn=task(ui.btn('Export tab',null,()=>{s.tab='export';s.saveMsg='';draw();},'Export'),'mode-export');
   const iBtn=task(ui.btn('Import or convert tab',null,()=>{s.tab='import';s.saveMsg='';draw();},'Import / Convert'),'mode-import');
   ui.attr(eBtn,'aria-pressed',s.tab==='export');
   ui.attr(iBtn,'aria-pressed',s.tab==='import');
   modes.append(eBtn,iBtn);
   wrap.append(modes);

   if(s.tab==='export'){
    const form=ui.el('div','interchange-form');
    const summary=ui.el('div','interchange-source-line');
    summary.append(
     ui.el('small','muted',data?.rate?data.width+'×'+data.height:'Movie'),
     ui.el('strong','',(data?.clips?.length||0)+' clips · '+(data?.rate||'30')+' fps'),
    );
    form.append(summary);

    const fmtSel=task(ui.choice('Export format',FORMATS.map(([k,l,ext])=>[k,l+' ('+ext+')']),s.exportFormat,v=>{
     s.exportFormat=v;s.exportErr='';draw();
    }),'interchange-export-format');
    form.append(ui.field('Format',fmtSel));
    const fmtInfo=FORMATS.find(f=>f[0]===s.exportFormat);
    if(fmtInfo)form.append(ui.el('p','tool-line small',fmtInfo[3]));

    const more=ui.el('details','tool-more');more.append(ui.el('summary','','Options'));
    const stIn=task(ui.el('input'),'interchange-export-start');
    stIn.type='text';stIn.maxLength=16;stIn.placeholder='00:00:00:00';stIn.value=s.exportStart;
    stIn.oninput=()=>{s.exportStart=stIn.value;};
    more.append(ui.field('Start TC',stIn));
    if(DROP_RATES.has(String(data?.rate||''))){
     const dl=ui.el('label','tool-place'),dcb=task(ui.el('input'),'interchange-drop');
     dcb.type='checkbox';dcb.checked=s.exportDrop;dcb.onchange=()=>{s.exportDrop=dcb.checked;draw();};
     dl.append(dcb,ui.el('span','','Drop-frame timecode'));more.append(dl);
    }
    const vl=ui.el('label','tool-place'),vcb=task(ui.el('input'),'interchange-verify');
    vcb.type='checkbox';vcb.checked=s.exportVerify;vcb.onchange=()=>{s.exportVerify=vcb.checked;draw();};
    vl.append(vcb,ui.el('span','','Verify roundtrip read-back'));more.append(vl);
    form.append(more);

    const go=task(ui.btn('Prepare and check export','export',runExport,s.exportBusy?'Checking…':'Prepare & check','commit'),'interchange-export');
    go.disabled=s.exportBusy;
    form.append(ui.row(go));
    wrap.append(form);

    if(s.exportErr){
     const p=ui.el('p','tool-line strong',s.exportErr);ui.attr(p,'role','status');wrap.append(p);
    }
    if(s.saveMsg){
     const p=ui.el('p','tool-line small',s.saveMsg);ui.attr(p,'role','status');wrap.append(p);
    }

    if(s.exportRes){
     const r=s.exportRes;
     const card=ui.el('div','interchange-card');
     const head=ui.el('div','interchange-card-head');
     head.append(ui.el('strong','',r.file_name),renderVerifiedBadge(r.verified_roundtrip)||ui.el('span','interchange-badge',formatBytes(r.bytes)));
     card.append(head);
     const metrics=ui.el('div','interchange-metrics');
     metrics.append(metricRow('Size',formatBytes(r.bytes)));
     metrics.append(metricRow('Rate',r.timeline?.rate||''));
     metrics.append(metricRow('Clips',r.timeline?.clips??0));
     metrics.append(metricRow('Tracks',(r.timeline?.video_tracks||0)+'V / '+(r.timeline?.audio_tracks||0)+'A'));
     if(r.verified_roundtrip?.ok){
      metrics.append(metricRow('Read back',r.verified_roundtrip.read_clips+' clips · '+r.verified_roundtrip.readback_issues+' issue(s)'));
     }
     card.append(metrics);
     card.append(renderReportBlock(r.counts,r.report,s.exportFilter,f=>{s.exportFilter=f;draw();},'exp'));
     card.append(ui.row(task(ui.btn('Save exported file','export',()=>saveStaged(r.save_token,r.file_name),'Save file…','commit'),'interchange-save')));
     wrap.append(card);
    }
   }else{
    const form=ui.el('div','interchange-form');
    const pickRow=ui.row(task(ui.btn('Choose timeline file','media',chooseTimeline,s.timeline?'Change file…':'Choose timeline…',''),'choose-timeline'));
    form.append(pickRow);
    const tlLine=ui.el('div','interchange-source-line');
    if(s.timeline){
     tlLine.append(ui.el('strong','',s.timeline.label),ui.el('span','interchange-badge',String(s.timeline.ext||'').toUpperCase()));
    }else{
     tlLine.append(ui.el('small','muted','No timeline selected (.otio, .edl, .xml, .fcpxml)'));
    }
    form.append(tlLine);

    if(s.timeline?.ext==='edl'){
     const er=task(ui.choice('EDL frame rate',EDL_RATES,s.edlRate,v=>{s.edlRate=v;s.importErr='';draw();}),'interchange-edl-rate');
     form.append(ui.field('EDL rate',er));
    }

    const more=ui.el('details','tool-more');more.append(ui.el('summary','','Options & relink'));
    const stIn=task(ui.el('input'),'interchange-import-start');
    stIn.type='text';stIn.maxLength=16;stIn.placeholder='00:00:00:00';stIn.value=s.importStart;
    stIn.oninput=()=>{s.importStart=stIn.value;};
    more.append(ui.field('Start TC',stIn));
    const seqIn=task(ui.el('input'),'interchange-seq');
    seqIn.type='text';seqIn.maxLength=80;seqIn.placeholder='Optional sequence name';seqIn.value=s.importSeq;
    seqIn.oninput=()=>{s.importSeq=seqIn.value;};
    more.append(ui.field('Sequence',seqIn));

    const fRow=ui.row(task(ui.btn('Choose search folder','media',chooseFolder,'Search folder…'),'interchange-folder'));
    if(s.searchFolder){
     const chip=ui.el('span','interchange-folder-chip');
     chip.append(ui.el('span','',s.searchFolder.label),ui.btn('Remove folder','close',()=>{s.searchFolder=null;draw();},'×'));
     fRow.append(chip);
    }
    more.append(fRow);
    const tl=ui.el('label','tool-place'),tcb=task(ui.el('input'),'interchange-takes');
    tcb.type='checkbox';tcb.checked=s.searchTakes;tcb.onchange=()=>{s.searchTakes=tcb.checked;draw();};
    tl.append(tcb,ui.el('span','','Search Studio takes folder'));more.append(tl);
    form.append(more);

    const impBtn=task(ui.btn('Inspect for Studio','search',runImport,s.importBusy?'Inspecting…':'Inspect for Studio','commit'),'interchange-import');
    impBtn.disabled=!s.timeline||s.importBusy;
    form.append(ui.row(impBtn));
    wrap.append(form);

    if(s.importErr){
     const p=ui.el('p','tool-line strong',s.importErr);ui.attr(p,'role','status');wrap.append(p);
    }
    if(s.saveMsg){
     const p=ui.el('p','tool-line small',s.saveMsg);ui.attr(p,'role','status');wrap.append(p);
    }

    if(s.importRes){
     const r=s.importRes;
     const card=ui.el('div','interchange-card');
     const head=ui.el('div','interchange-card-head');
     head.append(ui.el('strong','',r.timeline?.name||'Timeline'),ui.el('span','interchange-badge',String(r.source_format||'').toUpperCase()));
     card.append(head);
     const metrics=ui.el('div','interchange-metrics');
     metrics.append(metricRow('Rate',r.timeline?.rate||''));
     metrics.append(metricRow('Start',r.timeline?.start||''));
     metrics.append(metricRow('Clips',r.timeline?.clips??0));
     metrics.append(metricRow('Tracks',(r.timeline?.video_tracks||0)+'V / '+(r.timeline?.audio_tracks||0)+'A'));
     const relinked=(r.media||[]).filter(m=>m.status==='relinked').length;
     const offline=(r.media||[]).filter(m=>m.status!=='relinked').length;
     metrics.append(metricRow('Media',relinked+' relinked · '+offline+' offline'));
     card.append(metrics);
     card.append(renderReportBlock(r.counts,r.report,s.importFilter,f=>{s.importFilter=f;draw();},'imp'));
     if(r.relink_matches?.length){
      const rl=ui.el('label','tool-place'),rcb=task(ui.el('input'),'interchange-relink-toggle');
      rcb.type='checkbox';rcb.checked=s.relinkMatched;rcb.onchange=()=>{s.relinkMatched=rcb.checked;draw();};
      rl.append(rcb,ui.el('span','','Relink '+r.relink_matches.length+' matched file(s)'));
      card.append(rl);
     }
     card.append(ui.row(task(ui.btn('Open as new edit','new',openImported,'Open as new edit','commit'),'open-imported-movie')));
     wrap.append(card);
    }

    const cCard=ui.el('div','interchange-card');
    cCard.append(ui.el('strong','','Convert format'));
    const cFmt=task(ui.choice('Convert to format',FORMATS.map(([k,l,ext])=>[k,l+' ('+ext+')']),s.convertFormat,v=>{s.convertFormat=v;draw();}),'interchange-convert-format');
    cCard.append(ui.field('Target',cFmt));
    const cBtn=task(ui.btn('Convert timeline','redo',runConvert,s.convertBusy?'Converting…':'Convert',''),'interchange-convert');
    cBtn.disabled=!s.timeline||s.convertBusy;
    cCard.append(ui.row(cBtn));
    if(s.convertRes){
     const cr=s.convertRes;
     const cHead=ui.el('div','interchange-card-head');
     cHead.append(ui.el('strong','',cr.file_name),renderVerifiedBadge(cr.verified_roundtrip)||ui.el('span','interchange-badge',formatBytes(cr.bytes)));
     cCard.append(cHead);
     cCard.append(renderReportBlock(cr.counts,cr.report,s.convertFilter,f=>{s.convertFilter=f;draw();},'cvt'));
     cCard.append(ui.row(task(ui.btn('Save converted file','export',()=>saveStaged(cr.save_token,cr.file_name),'Save converted…','commit'),'interchange-convert-save')));
    }
    wrap.append(cCard);
   }

   if(held)((key&&wrap.querySelector('[data-task="'+key+'"]'))||wrap.querySelector('button:not([hidden]):not(:disabled)'))?.focus({preventScroll:true});
   else if(first)wrap.parentElement.scrollTop=0;
  };

  s.draw=draw;
  ui.panel('interchange-assist','Interchange',wrap,cleanup);
  draw();
 }

 const shows=()=>false;
 const draw=()=>{session?.draw?.();};
 const edited=()=>{if(session?.tab==='export')session?.draw?.();};
 const reset=()=>{session=null;};
 const keys=()=>false;

 return {install,open,shows,draw,edited,reset,keys,model};
})();
if(typeof module!=='undefined'&&module.exports)module.exports=interchangeAssist;
