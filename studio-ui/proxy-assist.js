'use strict';
// Editing proxies (frame-exact, all-intra) & moved-media relinking via media-proxy.
// Zero innerHTML. Exports always use originals; proxies are runtime-only playback sources.
const proxyAssist=(()=>{
 const TOOL='make-proxy';
 const HEIGHTS=[
  [360,'360p · Fast'],
  [540,'540p · Balanced'],
  [720,'720p · Sharp'],
  [1080,'1080p · Full HD'],
 ];

 const isVideoAsset=a=>!!a&&a.kind==='video';
 const isOfflineAsset=a=>!!a&&!!a.offline&&!a.held;
 const round1=n=>Math.round((Number(n)||0)*10)/10;

 function buildMakeRequest(asset,opts={}){
  if(!isVideoAsset(asset))throw Error('Select a video clip to make a proxy.');
  if(asset.offline)throw Error('Relink this video before making a proxy.');
  const h=Number(opts.height??540);
  if(!Number.isFinite(h)||h<180||h>2160)throw Error('Choose a proxy height between 180p and 2160p.');
  return {
   tool:TOOL,
   media:{
    id:asset.id,
    grant:asset.grant||'',
    size:asset.size??null,
    modified:asset.modified||null,
   },
   settings:{
    height:Math.round(h),
    gpu:!!opts.gpu,
   },
  };
 }

 function findProxyJobForAsset(jobs,assetId){
  if(!Array.isArray(jobs)||!assetId)return null;
  let best=null;
  for(const j of jobs){
   if(j?.tool!==TOOL||j.subject!==assetId||j.status!=='done'||j.result?.discarded)continue;
   if(!best||String(j.created||'')>=String(best.created||''))best=j;
  }
  return best;
 }

 function proxyPlaybackOffset(job){
  const v=Number(job?.result?.source_time_at_zero);
  return Number.isFinite(v)?v:0;
 }

 function buildRelinkRequest(assets,jobs,opts={}){
  const items=[];
  for(const a of assets||[]){
   if(!isOfflineAsset(a))continue;
   const size=Number(a.size||0);
   if(!(size>0))continue;
   const pJob=findProxyJobForAsset(jobs,a.id);
   const item={
    id:String(a.id),
    name:String(a.fileName||a.name||'media'),
    size:Math.round(size),
   };
   if(a.folderHint)item.folder_hint=String(a.folderHint);
   if(Number.isFinite(a.duration)&&a.duration>=0)item.duration=Number(a.duration);
   if(pJob?.id&&pJob.result?.source_sha256)item.proxy_job_id=pJob.id;
   items.push(item);
  }
  return {
   items,
   folders:Array.isArray(opts.folders)?opts.folders.filter(Boolean):[],
   library:opts.library!==false,
  };
 }

 function summarizeCheck(check){
  const status=check?.status||'ready';
  const map={
   ready:{label:check?.reconnected?'Reconnected':'Ready',warn:false},
   source_missing:{label:'Original missing',warn:true},
   source_changed:{label:'Original changed',warn:true},
   proxy_missing:{label:'Proxy gone',warn:true},
   proxy_changed:{label:'Proxy changed',warn:true},
  };
  const info=map[status]||{label:'Check needed',warn:true};
  return {
   status,
   label:info.label,
   warn:info.warn,
   message:String(check?.message||''),
   editReady:!!check?.edit_ready,
   exportReady:!!check?.export_ready,
   reconnected:!!check?.reconnected,
   checked:check?.checked||'content',
  };
 }

 function statusBadge(job){
  if(!job)return {label:'None',warn:false};
  if(job.result?.discarded)return {label:'Discarded',warn:false};
  const c=summarizeCheck(job.result?.check);
  return {label:c.label,warn:c.warn};
 }

 function formatRatio(bytes,sourceBytes,timesSmaller){
  const r=Number(timesSmaller);
  if(Number.isFinite(r)&&r>=1.05)return round1(r)+'× smaller';
  const b=Number(bytes||0),s=Number(sourceBytes||0);
  if(b>0&&s>0&&s>b)return round1(s/b)+'× smaller';
  if(b>0&&s>0)return 'Not smaller';
  return '';
 }

 const model={
  HEIGHTS,
  isVideoAsset,
  isOfflineAsset,
  buildMakeRequest,
  buildRelinkRequest,
  summarizeCheck,
  proxyPlaybackOffset,
  findProxyJobForAsset,
  statusBadge,
  formatRatio,
 };

 let T=null,ui=null,session=null;
 const lookedPaths=new Map();
 const task=(b,key)=>{b.dataset.task=key;return b;};

 function install(shared,bridge){T=shared;ui=bridge;}

 function metricRow(k,v){
  const r=ui.el('div','proxy-metric');
  r.append(ui.el('small','',k),ui.el('strong','',String(v)));
  return r;
 }

 function syncProxies(){
  if(!ui||!T)return;
  if(!ui.proxyPlayback())return;
  const jobs=T.byTool(TOOL);
  const assets=ui.allAssets?.()||[];
  for(const a of assets){
   if(!isVideoAsset(a))continue;
   const job=findProxyJobForAsset(jobs,a.id);
   if(!job){ui.setActiveProxy?.(a.id,null);continue;}
   const cached=lookedPaths.get(job.id);
   if(cached){
    ui.setActiveProxy?.(a.id,{
     jobId:job.id,
     path:cached,
     sourceTimeAtZero:proxyPlaybackOffset(job),
     width:job.result?.width||0,
     height:job.result?.height||0,
    });
    continue;
   }
   if(syncProxies.pending.has(job.id))continue;
   syncProxies.pending.add(job.id);
   T.ask('look',{id:job.id,index:0},T.who()).then(res=>{
    if(res?.path){
     lookedPaths.set(job.id,res.path);
     if(ui.proxyPlayback()){
      ui.setActiveProxy?.(a.id,{
       jobId:job.id,
       path:res.path,
       sourceTimeAtZero:proxyPlaybackOffset(job),
       width:job.result?.width||0,
       height:job.result?.height||0,
      });
     }
    }
   }).catch(()=>{}).finally(()=>syncProxies.pending.delete(job.id));
  }
 }
 syncProxies.pending=new Set();

 function open(assetId=null,initialTab='proxy'){
  if(!T||!ui)return;
  T.alone();
  const allAssets=ui.allAssets?.()||[];
  const selClip=ui.selected?.();
  const defaultAsset=assetId||selClip?.asset||allAssets.find(isVideoAsset)?.id||allAssets[0]?.id||null;

  const wrap=ui.body();wrap.classList.add('tool-sheet','proxy-sheet');
  const s={
   wrap,
   tab:initialTab==='relink'?'relink':'proxy',
   assetId:defaultAsset,
   height:540,
   gpu:false,
   folders:[],
   library:true,
   relinkResult:null,
   relinkBusy:false,
   relinkErr:'',
   checkBusy:false,
   discardConfirm:false,
   discardBusy:false,
   discardErr:'',
   allowNoOriginal:false,
   undoAt:-1,
   drawn:'',
   line:null,time:null,meter:null,goFront:null,
  };
  session=s;

  const cleanup=()=>{if(session===s)session=null;};

  const drawBusy=()=>{
   const box=ui.el('div','tool-busy');
   s.line=ui.el('p','tool-line strong');ui.attr(s.line,'role','status');
   s.time=ui.el('p','tool-line');
   s.meter=ui.el('progress');s.meter.max=1;ui.attr(s.meter,'aria-label','Proxy progress');
   s.goFront=ui.btn('Show it','list',()=>{const f=T.progress(TOOL,s.assetId).front;if(f)return T.reveal(f);},'Show it');
   box.append(
    s.line,s.meter,s.time,
    ui.row(task(ui.btn('Cancel','close',()=>T.stop(TOOL,s.assetId),'Cancel'),'stop'),s.goFront),
    ui.el('p','tool-line small','You can close this and keep editing.'),
   );
   wrap.append(box);
  };

  const runCheck=async(job,asset,quick=false)=>{
   s.checkBusy=true;s.discardErr='';draw();
   try{
    const args={id:job.id,quick:!!quick};
    if(asset&&!asset.offline&&asset.grant)args.media={grant:asset.grant};
    const res=await T.ask('proxy-check',args,T.who());
    if(res?.job)T.keep([res.job],T.who());
    if(session===s)syncProxies();
   }catch(e){
    if(session===s)s.discardErr=String(e.message||e);
   }finally{
    if(session===s){s.checkBusy=false;draw();}
   }
  };

  const runDiscard=async(job,asset,withoutOriginal=false)=>{
   s.discardBusy=true;s.discardErr='';draw();
   try{
    await ui.releaseProxy?.(asset?.id||job.subject);
    const args={id:job.id,without_original:!!withoutOriginal};
    if(asset&&!asset.offline&&asset.grant)args.media={grant:asset.grant};
    const res=await T.ask('proxy-discard',args,T.who());
    lookedPaths.delete(job.id);
    if(res?.job)T.keep([res.job],T.who());
    s.discardConfirm=false;
    s.allowNoOriginal=false;
    toast('Discarded proxy'+(res?.freed_bytes?' · freed '+ui.size(res.freed_bytes):''));
   }catch(e){
    const msg=String(e.message||e);
    s.discardErr=msg;
    if(msg.includes('may be the only copy left'))s.allowNoOriginal=true;
   }finally{
    if(session===s){s.discardBusy=false;draw();}
   }
  };

  const runSearch=async()=>{
   const assets=ui.allAssets?.()||[];
   const req=buildRelinkRequest(assets,T.byTool(TOOL),{
    folders:s.folders.map(f=>f.grant),
    library:s.library,
   });
   if(!req.items.length){s.relinkErr='No offline files with a known size to search for.';draw();return;}
   if(!req.folders.length&&!req.library){s.relinkErr='Add a folder or enable Studio library folders.';draw();return;}
   s.relinkBusy=true;s.relinkErr='';draw();
   try{
    s.relinkResult=await T.ask('proxy-relink',req,T.who());
   }catch(e){
    s.relinkErr=String(e.message||e);
   }finally{
    if(session===s){s.relinkBusy=false;draw();}
   }
  };

  const applyRelinkPairs=async(entries)=>{
   if(!entries.length)return;
   s.relinkBusy=true;s.relinkErr='';draw();
   try{
    const {paths}=await ui.adoptRelink(entries.map(e=>e.ticket));
    const pairs=entries.map((e,i)=>({id:e.id,path:paths[i]}));
    const {linked}=await ui.relinkAssets(pairs);
    s.undoAt=ui.revision();
    toast('Relinked '+linked+' file'+(linked===1?'':'s')+' · Ctrl+Z to undo');
    // Remove relinked items from cached result list and re-verify linked proxies.
    const doneIds=new Set(entries.map(e=>e.id));
    if(s.relinkResult?.items){
     s.relinkResult={
      ...s.relinkResult,
      items:s.relinkResult.items.filter(it=>!doneIds.has(it.id)),
     };
     s.relinkResult.matched=s.relinkResult.items.filter(it=>it.status==='matched').length;
     s.relinkResult.choose=s.relinkResult.items.filter(it=>it.status==='choose').length;
     s.relinkResult.not_found=s.relinkResult.items.filter(it=>it.status==='not_found').length;
    }
    const refreshed=ui.allAssets?.()||[];
    const jobs=T.byTool(TOOL);
    for(const id of doneIds){
     const pJob=findProxyJobForAsset(jobs,id);
     const asset=refreshed.find(a=>a.id===id);
     if(pJob&&asset&&!asset.offline){
      try{
       const res=await T.ask('proxy-check',{id:pJob.id,quick:false,media:{grant:asset.grant}},T.who());
       if(res?.job)T.keep([res.job],T.who());
      }catch{/* Check button remains available. */}
     }
    }
    syncProxies();
   }catch(e){
    s.relinkErr=String(e.message||e);
   }finally{
    if(session===s){s.relinkBusy=false;draw();}
   }
  };

  const draw=()=>{
   if(!wrap.isConnected){cleanup();return;}
   const assets=ui.allAssets?.()||[];
   const videoAssets=assets.filter(isVideoAsset);
   const offlineAssets=assets.filter(isOfflineAsset);
   if(!s.assetId||!videoAssets.some(a=>a.id===s.assetId)){
    s.assetId=videoAssets[0]?.id||null;
   }
   const asset=videoAssets.find(a=>a.id===s.assetId)||null;
   const jobs=T.byTool(TOOL);
   const pJob=asset?findProxyJobForAsset(jobs,asset.id):null;
   const last=asset?T.latest(TOOL,asset.id):null;
   const working=asset?T.busy(TOOL,asset.id):false;
   const startErr=asset?T.problem(TOOL,asset.id):'';
   const playbackOn=!!ui.proxyPlayback?.();
   const keySig=JSON.stringify([
    s.tab,s.assetId,s.height,s.gpu,playbackOn,
    videoAssets.map(a=>[a.id,a.offline,a.size]),
    offlineAssets.map(a=>[a.id,a.name,a.size]),
    working,startErr,last?.id,last?.status,last?.result?.check?.status,last?.result?.check?.reconnected,last?.result?.discarded,
    s.checkBusy,s.discardConfirm,s.discardBusy,s.discardErr,s.allowNoOriginal,
    s.library,s.folders.map(f=>f.label),s.relinkBusy,s.relinkErr,
    s.relinkResult?.items?.length,s.relinkResult?.matched,s.undoAt===ui.revision(),
   ]);

   if(s.drawn!==keySig){
    const held=wrap.contains(document.activeElement)?document.activeElement:null;
    const key=held?.dataset.task,first=!s.drawn;
    s.drawn=keySig;wrap.replaceChildren();s.line=null;

    // Mode tabs.
    const modes=ui.el('div','movie-segments proxy-modes');
    const pBtn=task(ui.btn('Proxies tab',null,()=>{s.tab='proxy';s.discardConfirm=false;draw();},'Proxies'),'mode-proxy');
    const rBtn=task(ui.btn('Relink tab',null,()=>{s.tab='relink';draw();},'Relink ('+offlineAssets.length+')'),'mode-relink');
    ui.attr(pBtn,'aria-pressed',s.tab==='proxy');
    ui.attr(rBtn,'aria-pressed',s.tab==='relink');
    modes.append(pBtn,rBtn);
    wrap.append(modes);

    if(s.tab==='proxy'){
     const toggleCard=ui.el('div','proxy-toggle-card');
     const tLbl=ui.el('label','tool-place');
     const tCb=task(ui.el('input'),'toggle-proxy-playback');
     tCb.type='checkbox';tCb.checked=playbackOn;
     tCb.onchange=()=>{ui.setProxyPlayback(tCb.checked);if(tCb.checked)syncProxies();draw();};
     tLbl.append(tCb,ui.el('span','','Use proxies for editing'));
     toggleCard.append(tLbl,ui.el('p','tool-line small','Exports always use originals.'));
     wrap.append(toggleCard);

     if(!videoAssets.length){
      wrap.append(ui.el('p','muted','Add a video clip to the movie to create editing proxies.'));
     }else{
      const form=ui.el('div','proxy-form');
      if(videoAssets.length>1){
       const aOpts=videoAssets.map(a=>[a.id,a.name+(a.offline?' (offline)':'')]);
       form.append(task(ui.choice('Video clip',aOpts,s.assetId,v=>{
        s.assetId=v;s.discardConfirm=false;s.discardErr='';s.allowNoOriginal=false;draw();
       }),'proxy-asset'));
      }else if(asset){
       const aHead=ui.el('div','proxy-asset-line');
       aHead.append(ui.el('strong','',asset.name),ui.el('small','muted',asset.width&&asset.height?asset.width+'×'+asset.height:''));
       form.append(aHead);
      }

      const hSel=task(ui.choice('Proxy quality',HEIGHTS.map(([h,l])=>[String(h),l]),String(s.height),v=>{
       s.height=Number(v);draw();
      }),'proxy-height');
      form.append(ui.field('Quality',hSel));

      const more=ui.el('details','tool-more');more.append(ui.el('summary','','Options'));
      const gLbl=ui.el('label','tool-place');
      const gCb=task(ui.el('input'),'proxy-gpu');gCb.type='checkbox';gCb.checked=s.gpu;
      gCb.onchange=()=>{s.gpu=gCb.checked;draw();};
      gLbl.append(gCb,ui.el('span','','Hardware decode (skips damage check)'));
      more.append(gLbl);
      form.append(more);
      wrap.append(form);

      if(working){
       drawBusy();
      }else{
       const goLabel=pJob?'Remake proxy':'Make proxy';
       const goBtn=task(ui.btn(goLabel,'film',()=>{
        const req=buildMakeRequest(asset,{height:s.height,gpu:s.gpu});
        s.discardConfirm=false;s.discardErr='';s.allowNoOriginal=false;
        return T.start(TOOL,asset.id,req);
       },goLabel,pJob?'':'commit'),'make-proxy');
       goBtn.disabled=!asset||asset.offline||!isVideoAsset(asset);
       wrap.append(ui.row(goBtn));
       if(asset?.offline){
        wrap.append(ui.row(task(ui.btn('Find moved original','link',()=>{s.tab='relink';draw();},'Find moved file'),'jump-relink')));
       }
      }

      if(!working&&(startErr||last&&last!==pJob&&last.status!=='done'&&!last.result?.discarded)){
       const text=startErr||(last.status==='cancelled'?'Cancelled. Nothing was changed.':last.error||'Could not make this proxy.');
       const p=ui.el('p','tool-line strong',text);ui.attr(p,'role','status');wrap.append(p);
      }

      if(pJob&&!working){
       const r=pJob.result,chk=summarizeCheck(r.check);
       const card=ui.el('div','proxy-card');
       const head=ui.el('div','proxy-card-head');
       head.append(
        ui.el('span','proxy-badge'+(chk.warn?' warn':''),chk.label),
        ui.el('span','proxy-meta',r.width+' × '+r.height),
       );
       card.append(head);

       const metrics=ui.el('div','proxy-metrics');
       const ratio=formatRatio(r.files?.[0]?.bytes,r.source_bytes,r.times_smaller);
       metrics.append(metricRow('Size',ui.size(r.files?.[0]?.bytes||0)+(ratio?' · '+ratio:'')));
       metrics.append(metricRow('Frames',(r.frames||0)+' · '+(r.frame_rate?String(r.frame_rate).replace(/\/1$/,'')+' fps':'—')));
       metrics.append(metricRow('Timing',r.start_timecode?'Exact · TC '+r.start_timecode:'Exact match'));
       if(r.audio_tracks!=null)metrics.append(metricRow('Audio',r.audio_tracks+' track'+(r.audio_tracks===1?'':'s')));
       card.append(metrics);

       if(chk.message&&(chk.warn||chk.reconnected)){
        card.append(ui.el('p','tool-line small',chk.message));
       }
       if(r.notes?.length){
        const ul=ui.el('ul','tool-list');
        for(const note of r.notes)ul.append(ui.el('li','',note));
        card.append(ul);
       }
       if(s.discardErr){
        const ep=ui.el('p','tool-line strong',s.discardErr);ui.attr(ep,'role','status');card.append(ep);
       }

       if(!s.discardConfirm){
        const vBtn=task(ui.btn('Verify proxy','check',()=>runCheck(pJob,asset,false),s.checkBusy?'Checking…':'Verify'),'verify-proxy');
        vBtn.disabled=s.checkBusy||s.discardBusy;
        const dBtn=task(ui.btn('Discard proxy','remove',()=>{s.discardConfirm=true;s.discardErr='';draw();},'Discard'),'discard-proxy');
        dBtn.disabled=s.discardBusy;
        card.append(ui.row(vBtn,dBtn));
       }else{
        card.append(ui.el('p','tool-line small','Deletes only the proxy file after confirming your original matches.'));
        const yes=task(ui.btn('Confirm discard','remove',()=>runDiscard(pJob,asset,false),s.discardBusy?'Discarding…':'Confirm discard','tool-danger'),'confirm-discard');
        yes.disabled=s.discardBusy;
        const keep=task(ui.btn('Keep proxy','close',()=>{s.discardConfirm=false;s.allowNoOriginal=false;s.discardErr='';draw();},'Keep'),'keep-proxy');
        keep.disabled=s.discardBusy;
        card.append(ui.row(yes,keep));
       }
       if(s.allowNoOriginal){
        const noOrig=task(ui.btn('Delete proxy without original','remove',()=>runDiscard(pJob,asset,true),'Delete without original','tool-danger'),'discard-without-original');
        noOrig.disabled=s.discardBusy;
        card.append(ui.row(noOrig));
       }
       wrap.append(card);
      }
     }
    }else{
     // Relink tab.
     const offBox=ui.el('div','proxy-card');
     const oHead=ui.el('div','proxy-card-head');
     oHead.append(ui.el('strong','','Offline files'),ui.el('span','proxy-meta',offlineAssets.length+' missing'));
     offBox.append(oHead);
     if(!offlineAssets.length){
      offBox.append(ui.el('p','tool-line small','Every file in this movie is linked.'));
     }else{
      for(const a of offlineAssets){
       const pJob=findProxyJobForAsset(jobs,a.id);
       const item=ui.el('div','proxy-offline-row');
       const info=ui.el('div','proxy-offline-info');
       info.append(
        ui.el('strong','',a.name),
        ui.el('small','muted',[a.size?ui.size(a.size):'Size unknown',a.duration?round1(a.duration)+'s':''].filter(Boolean).join(' · ')),
       );
       item.append(info);
       if(pJob?.result?.source_sha256)item.append(ui.el('span','proxy-badge','Hash proven'));
       offBox.append(item);
      }
     }
     wrap.append(offBox);

     const fBox=ui.el('div','proxy-card');
     const lLbl=ui.el('label','tool-place');
     const lCb=task(ui.el('input'),'relink-library');lCb.type='checkbox';lCb.checked=s.library;
     lCb.onchange=()=>{s.library=lCb.checked;draw();};
     lLbl.append(lCb,ui.el('span','','Studio library folders'));
     fBox.append(lLbl);

     if(s.folders.length){
      const chips=ui.el('div','proxy-folder-chips');
      s.folders.forEach((f,idx)=>{
       const chip=ui.el('span','proxy-folder-chip');
       chip.append(ui.el('span','',f.label));
       const rm=task(ui.btn('Remove '+f.label,'close',()=>{s.folders.splice(idx,1);draw();},'×'),'remove-folder-'+idx);
       chip.append(rm);
       chips.append(chip);
      });
      fBox.append(chips);
     }
     const addBtn=task(ui.btn('Add folder to search','folder',async()=>{
      try{
       const res=await ui.chooseFolder?.();
       if(res?.folder?.grant&&!s.folders.some(f=>f.grant===res.folder.grant)){
        s.folders.push(res.folder);
        draw();
       }
      }catch(e){s.relinkErr=String(e.message||e);draw();}
     },'Add folder…'),'relink-add-folder');
     fBox.append(ui.row(addBtn));
     wrap.append(fBox);

     const hasMatched=!!s.relinkResult?.items?.some(it=>it.status==='matched'&&it.match?.ticket);
     const searchBtn=task(ui.btn('Find moved files','search',runSearch,s.relinkBusy?'Searching…':'Find moved files',hasMatched?'':'commit'),'relink-search');
     searchBtn.disabled=s.relinkBusy||!offlineAssets.length;
     const actRow=ui.row(searchBtn);
     if(s.undoAt===ui.revision())actRow.append(task(ui.btn('Undo','back',()=>{ui.undo();draw();},'Undo'),'undo-relink'));
     wrap.append(actRow);

     if(s.relinkErr){
      const ep=ui.el('p','tool-line strong',s.relinkErr);ui.attr(ep,'role','status');wrap.append(ep);
     }

     if(s.relinkResult){
      const rr=s.relinkResult;
      const resCard=ui.el('div','proxy-card proxy-relink-results');
      const rHead=ui.el('div','proxy-card-head');
      rHead.append(
       ui.el('strong','',rr.matched+' matched · '+rr.choose+' choose · '+rr.not_found+' missing'),
       ui.el('span','proxy-meta',(rr.searched_files||0)+' files'),
      );
      resCard.append(rHead);

      const matchedEntries=(rr.items||[]).filter(it=>it.status==='matched'&&it.match?.ticket).map(it=>({id:it.id,ticket:it.match.ticket}));
      if(matchedEntries.length){
       const applyBtn=task(ui.btn('Relink all matched files','link',()=>applyRelinkPairs(matchedEntries),'Relink matched ('+matchedEntries.length+')','commit'),'relink-apply-matched');
       applyBtn.disabled=s.relinkBusy;
       resCard.append(ui.row(applyBtn));
      }

      for(const it of rr.items||[]){
       const aObj=assets.find(a=>a.id===it.id);
       const itemCard=ui.el('div','proxy-relink-item');
       const iHead=ui.el('div','proxy-card-head');
       iHead.append(
        ui.el('strong','',aObj?.name||it.id),
        ui.el('span','proxy-badge'+(it.status==='matched'?'':' warn'),it.status==='matched'?'Matched · '+(it.proof||'details'):it.status==='choose'?'Choose':'Not found'),
       );
       itemCard.append(iHead);
       if(it.message)itemCard.append(ui.el('p','tool-line small',it.message));
       if(it.status==='matched'&&it.match){
        const where=[it.match.parent_name,it.match.file_name].filter(Boolean).join(' / ');
        itemCard.append(ui.el('p','tool-line strong',where));
       }
       if(it.candidates?.length){
        for(const [ci,cand] of it.candidates.entries()){
         const cBox=ui.el('div','proxy-cand');
         const cWhere=[cand.parent_name,cand.file_name].filter(Boolean).join(' / ');
         cBox.append(ui.el('strong','',cWhere));
         if(cand.reasons?.length)cBox.append(ui.el('small','muted',cand.reasons.join(' · ')));
         const useBtn=task(ui.btn('Use '+cand.file_name,'check',()=>applyRelinkPairs([{id:it.id,ticket:cand.ticket}]),'Use this'),'relink-use-'+it.id+'-'+ci);
         useBtn.disabled=s.relinkBusy;
         cBox.append(ui.row(useBtn));
         itemCard.append(cBox);
        }
       }
       if(it.status!=='matched'&&aObj){
        itemCard.append(ui.row(task(ui.btn('Choose file manually','link',()=>ui.relinkManual?.(aObj.id),'Choose file…'),'relink-manual-'+it.id)));
       }
       resCard.append(itemCard);
      }
      if(rr.skipped_folders?.count>0){
       resCard.append(ui.el('p','tool-line small',rr.skipped_folders.count+' folder'+(rr.skipped_folders.count===1?'':'s')+' skipped. '+(rr.skipped_folders.reasons||[]).join(' ')));
      }
      wrap.append(resCard);
     }
    }

    if(held)((key&&wrap.querySelector('[data-task="'+key+'"]'))||wrap.querySelector('button:not([hidden]):not(:disabled)'))?.focus({preventScroll:true});
    else if(first)wrap.parentElement.scrollTop=0;
   }

   if(s.line&&asset){
    const p=T.progress(TOOL,asset.id);
    if(s.line.textContent!==p.line)s.line.textContent=p.line;
    s.time.textContent=p.time;s.time.hidden=!p.time;
    s.goFront.hidden=!p.front;
    s.meter.hidden=p.value==null;if(p.value!=null)s.meter.value=p.value;
   }
  };

  s.draw=draw;
  ui.panel('proxy-assist','Proxies & relink',wrap,cleanup);
  draw();
  T.look().then(()=>{if(session===s){syncProxies();draw();}}).catch(()=>{});
 }

 function openHere(tab='proxy'){
  const allAssets=ui.allAssets?.()||[];
  const hasOff=allAssets.some(isOfflineAsset);
  const c=ui.selected?.();
  if(tab==='relink'||(!c&&hasOff))return open(null,'relink');
  const asset=c?c.asset:allAssets.find(isVideoAsset)?.id||null;
  return open(asset,tab);
 }

 const shows=(subject,tool)=>!!(session?.wrap.isConnected&&tool===TOOL&&(session.assetId===subject||!session.assetId));
 const draw=()=>{syncProxies();session?.draw?.();};
 const edited=()=>{session?.draw?.();};
 const reset=()=>{session=null;lookedPaths.clear();syncProxies.pending.clear();};
 const keys=()=>false;

 return {install,open,openHere,shows,draw,edited,reset,keys,syncProxies,model};
})();
if(typeof module!=='undefined'&&module.exports)module.exports=proxyAssist;
