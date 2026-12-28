'use strict';
// Automated best-frame thumbnail picker & key-art designer/renderer via media-thumbs.
// Zero innerHTML. Strictly preserves per-picture likeness approval before creating designs.
const thumbsAssist=(()=>{
 const PICK_TOOL='pick-thumbs';
 const DESIGN_TOOL='design-thumbs';
 const COUNTS=[4,6,9,12];
 const FORMATS=[
  ['youtube','YouTube 16:9'],
  ['vertical','Vertical 9:16'],
  ['square','Square 1:1'],
 ];
 const TYPEFACES=[
  ['solid','Solid'],
  ['tall','Tall'],
  ['wide','Wide'],
  ['serif','Serif'],
 ];
 const ALIGNS=[
  ['left','Left'],
  ['center','Center'],
  ['right','Right'],
 ];

 const isVisualClip=(c,a)=>!!c&&!!a&&!a.offline&&['video','image'].includes(c.kind);
 const round2=n=>Math.round((Number(n)||0)*100)/100;
 const clock=s=>{const n=Math.max(0,Number(s)||0),m=Math.floor(n/60);return m+':'+(n%60).toFixed(1).padStart(4,'0');};

 function formatBytes(bytes){
  const n=Number(bytes||0);
  if(n>=1e6)return (n/1e6).toFixed(2)+' MB';
  if(n>=1e3)return Math.round(n/1e3)+' KB';
  return n+' B';
 }

 function buildPickRequest(clip,asset,opts={}){
  if(!isVisualClip(clip,asset))throw Error('Select a video or image clip first.');
  const count=Number(opts.count??6);
  if(!Number.isFinite(count)||count<1||count>12)throw Error('Choose between 1 and 12 frames.');
  const settings={count:Math.round(count)};
  if(asset.kind==='video'&&opts.range&&Array.isArray(opts.range)&&opts.range.length===2){
   const s=Number(opts.range[0]),e=Number(opts.range[1]);
   if(Number.isFinite(s)&&Number.isFinite(e)&&s>=0&&e>s){
    settings.start=round2(s);
    settings.end=round2(e);
   }
  }
  return {
   tool:PICK_TOOL,
   media:{id:asset.id,grant:asset.grant||'',size:asset.size??null,modified:asset.modified||null},
   settings,
  };
 }

 function buildConsentAnswer(pictureId,answer,namesText='',approver=''){
  const pic=String(pictureId||'').trim();
  if(!pic)throw Error('Run thumbnail generation first to identify the picture.');
  const kind=String(answer||'').trim();
  if(!['approved','nobody','not_real'].includes(kind))throw Error('Choose a likeness approval option.');
  if(kind==='nobody')return {picture:pic,answer:'nobody'};
  const by=String(approver||'').trim();
  if(!by)throw Error(kind==='approved'?'Enter who approved this thumbnail.':'Enter who confirmed this is not a real person.');
  if(kind==='not_real')return {picture:pic,answer:'not_real',approved_by:by};
  const names=String(namesText||'').split(',').map(x=>x.trim()).filter(Boolean);
  if(!names.length)throw Error('Enter the name of each person shown.');
  return {picture:pic,answer:'approved',names,approved_by:by};
 }

 function buildDesignRequest(clip,asset,opts={}){
  if(!isVisualClip(clip,asset))throw Error('Select a video or image clip first.');
  const title=String(opts.title||'').trim();
  if(!title)throw Error('Enter a thumbnail title first.');
  const formats=Array.isArray(opts.formats)&&opts.formats.length?opts.formats.filter(f=>['youtube','vertical','square'].includes(f)):['youtube'];
  if(!formats.length)throw Error('Select at least one output format.');
  const pic={};
  if(opts.pickJobId&&opts.frameIndex){
   pic.pick_job_id=String(opts.pickJobId);
   pic.frame_index=Number(opts.frameIndex);
  }else if(asset.kind==='video'){
   pic.time=round2(Math.max(0,Number(opts.time??0)));
  }
  const settings={title,formats,pictures:[pic],type_variants:false};
  const shortTitle=String(opts.shortTitle||'').trim();
  if(shortTitle)settings.short_title=shortTitle;
  if(opts.typeface&&['solid','tall','wide','serif'].includes(opts.typeface))settings.typeface=opts.typeface;
  const color=String(opts.accentColor||'').trim();
  if(/^#[0-9a-f]{6}$/i.test(color))settings.colors=[color.toUpperCase()];
  if(Array.isArray(opts.people)&&opts.people.length)settings.people=opts.people;
  return {
   tool:DESIGN_TOOL,
   media:{id:asset.id,grant:asset.grant||'',size:asset.size??null,modified:asset.modified||null},
   settings,
  };
 }

 function buildRenderRequest(jobId,designName,edits={}){
  if(!jobId||!designName)throw Error('Select a thumbnail design first.');
  const clean={};
  if(edits.text!=null){
   const t=String(edits.text).trim();
   if(!t)throw Error('Enter a thumbnail title.');
   clean.text=t;
  }
  if(edits.typeface&&['solid','tall','wide','serif'].includes(edits.typeface))clean.typeface=edits.typeface;
  if(edits.align&&['left','center','right'].includes(edits.align))clean.align=edits.align;
  if(typeof edits.capitals==='boolean')clean.capitals=edits.capitals;
  if(edits.ink&&/^#[0-9a-f]{6}$/i.test(edits.ink))clean.ink=edits.ink.toUpperCase();
  if(edits.background&&/^#[0-9a-f]{6}$/i.test(edits.background))clean.background=edits.background.toUpperCase();
  return {id:String(jobId),design:String(designName),edits:clean};
 }

 function applyThumbStillToMovie(data,asset,at,M){
  if(!data||!asset||!M?.placement)throw Error('Select a thumbnail image to add.');
  if(!Array.isArray(data.assets))data.assets=[];
  const same=data.assets.find(x=>x.id===asset.id||(x.path&&x.path===asset.path&&x.size===asset.size&&String(x.modified)===String(asset.modified)));
  const use=same||asset;
  if(!same)data.assets.push(asset);
  return M.placement(data,use,at,null,'add');
 }

 const model={
  COUNTS,
  FORMATS,
  TYPEFACES,
  ALIGNS,
  isVisualClip,
  formatBytes,
  buildPickRequest,
  buildConsentAnswer,
  buildDesignRequest,
  buildRenderRequest,
  applyThumbStillToMovie,
 };

 let T=null,ui=null,session=null;
 const urlCache=new Map();
 const blobUrls=new Set();
 const task=(b,key)=>{b.dataset.task=key;return b;};

 function clearBlobs(){
  for(const u of blobUrls){try{URL.revokeObjectURL(u);}catch{}}
  blobUrls.clear();
  urlCache.clear();
 }

 function loadLookImage(imgEl,jobId,index,rev=1){
  const key=jobId+':'+index+':'+rev;
  const cached=urlCache.get(key);
  if(cached){imgEl.src=cached;return;}
  T.ask('look',{id:jobId,index},T.who()).then(async res=>{
   if(!res?.path||!imgEl.isConnected)return;
   const rawUrl=ui.source(res.path);
   if(rev>1&&typeof fetch==='function'&&typeof URL?.createObjectURL==='function'){
    try{
     const resp=await fetch(rawUrl,{cache:'reload'});
     const blob=await resp.blob();
     const bUrl=URL.createObjectURL(blob);
     blobUrls.add(bUrl);
     urlCache.set(key,bUrl);
     if(imgEl.isConnected)imgEl.src=bUrl;
     return;
    }catch{/* fall back to direct source */}
   }
   urlCache.set(key,rawUrl);
   if(imgEl.isConnected)imgEl.src=rawUrl;
  }).catch(()=>{});
 }

 function install(shared,bridge){T=shared;ui=bridge;}

 function metricRow(k,v){
  const r=ui.el('div','thumbs-metric');
  r.append(ui.el('small','',k),ui.el('strong','',String(v)));
  return r;
 }

 function open(clipOrAssetId=null,initialTab='pick'){
  if(!T||!ui)return;
  T.alone();
  let c=clipOrAssetId?ui.clip(clipOrAssetId):ui.selected();
  if(!c&&clipOrAssetId){
   const found=ui.clips?.().find(x=>x.asset===clipOrAssetId);
   if(found)c=found;
  }
  const a=c&&ui.media(c);
  if(!isVisualClip(c,a))throw Error('Select a video or image clip on the timeline first.');

  const wrap=ui.body();wrap.classList.add('tool-sheet','thumbs-sheet');
  const s={
   wrap,
   clipId:c.id,
   assetId:a.id,
   tab:initialTab==='design'?'design':'pick',
   count:6,
   rangeOnly:false,
   selectedFrameIdx:null,
   usePicked:null, // { jobId, frameIndex, time, picId }
   title:'',
   shortTitle:'',
   formats:{youtube:true,vertical:false,square:false},
   typeface:'',
   accentColor:'#FFD400',
   consentChoice:'',
   consentNames:'',
   consentApprover:'',
   showCompare:false,
   selectedDesignName:null,
   editDraft:{},
   editBusy:false,
   editErr:'',
   undoAt:-1,
   drawn:'',
   line:null,time:null,meter:null,goFront:null,
  };
  session=s;

  const cleanup=()=>{if(session===s)session=null;};

  const activeTool=()=>s.tab==='pick'?PICK_TOOL:DESIGN_TOOL;

  const drawBusy=()=>{
   const tool=activeTool();
   const box=ui.el('div','tool-busy');
   s.line=ui.el('p','tool-line strong');ui.attr(s.line,'role','status');
   s.time=ui.el('p','tool-line');
   s.meter=ui.el('progress');s.meter.max=1;ui.attr(s.meter,'aria-label','Thumbnail progress');
   s.goFront=ui.btn('Show it','list',()=>{const f=T.progress(tool,s.assetId).front;if(f)return T.reveal(f);},'Show it');
   box.append(
    s.line,s.meter,s.time,
    ui.row(task(ui.btn('Cancel','close',()=>T.stop(tool,s.assetId),'Cancel'),'stop'),s.goFront),
    ui.el('p','tool-line small','You can close this and keep editing.'),
   );
   wrap.append(box);
  };

  const rangeSecs=()=>{
   const cNow=ui.clip(s.clipId),r=ui.range?.();
   if(!cNow||!r)return null;
   const lo=Math.max(cNow.at,r[0]),hi=Math.min(movieModel.end(cNow),r[1]);
   if(hi<=lo)return null;
   const fps=Math.max(1,ui.fps()),spd=cNow.speed??1;
   return [(cNow.src||0)+(lo-cNow.at)*spd/fps,(cNow.src||0)+(hi-cNow.at)*spd/fps];
  };

  const playheadSec=()=>{
   const cNow=ui.clip(s.clipId);
   if(!cNow)return 0;
   const fps=Math.max(1,ui.fps()),spd=cNow.speed??1;
   return Math.max(0,(cNow.src||0)+(ui.now()-cNow.at)*spd/fps);
  };

  const runPick=()=>{
   const cNow=ui.clip(s.clipId),aNow=cNow&&ui.media(cNow);
   const req=buildPickRequest(cNow,aNow,{count:s.count,range:s.rangeOnly?rangeSecs():null});
   s.selectedFrameIdx=null;s.editErr='';
   return T.start(PICK_TOOL,aNow.id,req);
  };

  const runDesign=latestDesign=>{
   const cNow=ui.clip(s.clipId),aNow=cNow&&ui.media(cNow);
   const fmts=FORMATS.map(f=>f[0]).filter(k=>s.formats[k]);
   const qPic=latestDesign?.result?.status==='needs_approval'?latestDesign.result.questions?.[0]?.picture:null;
   const picId=qPic||s.usePicked?.picId||'';
   let people=[];
   if(s.consentChoice&&picId){
    people=[buildConsentAnswer(picId,s.consentChoice,s.consentNames,s.consentApprover)];
   }
   const req=buildDesignRequest(cNow,aNow,{
    title:s.title,
    shortTitle:s.shortTitle,
    formats:fmts,
    typeface:s.typeface||undefined,
    accentColor:s.accentColor,
    pickJobId:s.usePicked?.jobId||null,
    frameIndex:s.usePicked?.frameIndex||null,
    time:s.usePicked?null:playheadSec(),
    people,
   });
   s.editErr='';s.showCompare=false;
   return T.start(DESIGN_TOOL,aNow.id,req);
  };

  const runRerender=async(job,design)=>{
   s.editBusy=true;s.editErr='';draw();
   try{
    const req=buildRenderRequest(job.id,design.name,s.editDraft);
    const res=await T.ask('thumbs-render',req,T.who());
    if(res?.job)T.keep([res.job],T.who());
    s.editDraft={};
    toast('Re-rendered '+design.layout);
   }catch(e){
    s.editErr=String(e.message||e);
   }finally{
    if(session===s){s.editBusy=false;draw();}
   }
  };

  const saveFile=async(jobId,index)=>{
   try{
    const res=await T.ask('save',{id:jobId,index},T.who());
    if(res?.saved)toast('Saved thumbnail');
   }catch(e){s.editErr=String(e.message||e);draw();}
  };

  const addToMovie=async(jobId,index)=>{
   try{
    const res=await T.ask('look',{id:jobId,index},T.who());
    if(!res?.path)throw Error('Could not open thumbnail file.');
    const asset=await ui.importFile(res.path);
    ui.edit('Add thumbnail to movie',d=>applyThumbStillToMovie(d,asset,ui.now(),movieModel));
    s.undoAt=ui.revision();
    toast('Added thumbnail · Ctrl+Z to undo');
    draw();
   }catch(e){s.editErr=String(e.message||e);draw();}
  };

  const draw=()=>{
   if(!wrap.isConnected){cleanup();return;}
   const clip=ui.clip(s.clipId),asset=clip&&ui.media(clip);
   const pickJob=asset?T.of(PICK_TOOL,asset.id).findLast(j=>j.status==='done'):null;
   const pickLast=asset?T.latest(PICK_TOOL,asset.id):null;
   const designJob=asset?T.of(DESIGN_TOOL,asset.id).findLast(j=>j.status==='done'):null;
   const designLast=asset?T.latest(DESIGN_TOOL,asset.id):null;
   const pickBusy=asset?T.busy(PICK_TOOL,asset.id):false;
   const designBusy=asset?T.busy(DESIGN_TOOL,asset.id):false;
   const startErr=asset?T.problem(activeTool(),asset.id):'';

   const selDesignRev=designJob?.result?.designs?.find(d=>d.name===s.selectedDesignName)?.revision||1;
   const keySig=JSON.stringify([
    s.tab,s.count,s.rangeOnly,s.selectedFrameIdx,s.usePicked?.jobId,s.usePicked?.frameIndex,
    s.formats,s.typeface,s.consentChoice,s.showCompare,s.selectedDesignName,selDesignRev,
    pickBusy,designBusy,startErr,pickJob?.id,pickLast?.id,pickLast?.status,
    designJob?.id,designJob?.result?.status,designJob?.result?.ready,designLast?.id,designLast?.status,
    s.editBusy,s.editErr,s.undoAt===ui.revision(),
   ]);

   if(s.drawn!==keySig){
    const held=wrap.contains(document.activeElement)?document.activeElement:null;
    const key=held?.dataset.task,first=!s.drawn;
    s.drawn=keySig;wrap.replaceChildren();s.line=null;

    const modes=ui.el('div','movie-segments thumbs-modes');
    const pBtn=task(ui.btn('Pick frames tab',null,()=>{s.tab='pick';s.editErr='';draw();},'Pick frames'),'mode-pick');
    const dBtn=task(ui.btn('Design art tab',null,()=>{s.tab='design';s.editErr='';draw();},'Design art'),'mode-design');
    ui.attr(pBtn,'aria-pressed',s.tab==='pick');
    ui.attr(dBtn,'aria-pressed',s.tab==='design');
    modes.append(pBtn,dBtn);
    wrap.append(modes);

    if(!clip||!asset){
     wrap.append(ui.el('p','muted','Select a video or image clip to pick frames or design thumbnails.'));
     return;
    }

    if(s.tab==='pick'){
     const form=ui.el('div','thumbs-form');
     const cSel=task(ui.choice('Frame count',COUNTS.map(n=>[String(n),n+' frames']),String(s.count),v=>{s.count=Number(v);draw();}),'thumbs-count');
     form.append(ui.field('Frames',cSel));
     if(ui.range?.()&&asset.kind==='video'){
      const rl=ui.el('label','tool-place'),rcb=task(ui.el('input'),'thumbs-range');
      rcb.type='checkbox';rcb.checked=s.rangeOnly;rcb.onchange=()=>{s.rangeOnly=rcb.checked;draw();};
      rl.append(rcb,ui.el('span','','Clip range only'));
      form.append(rl);
     }
     wrap.append(form);

     if(pickBusy){
      drawBusy();
     }else{
      const lbl=pickJob?'Pick again':'Find best frames';
      const go=task(ui.btn(lbl,'search',runPick,lbl,pickJob?'':'commit'),'pick-thumbs');
      go.disabled=!isVisualClip(clip,asset);
      wrap.append(ui.row(go));
     }

     if(!pickBusy&&(startErr||pickLast&&pickLast!==pickJob&&pickLast.status!=='done')){
      const text=startErr||(pickLast.status==='cancelled'?'Cancelled. Nothing was changed.':pickLast.error||'Could not pick frames.');
      const p=ui.el('p','tool-line strong',text);ui.attr(p,'role','status');wrap.append(p);
     }

     if(pickJob&&!pickBusy){
      const r=pickJob.result,frames=r.frames||[];
      if(s.selectedFrameIdx==null&&frames.length)s.selectedFrameIdx=0;
      const grid=ui.el('div','thumbs-grid');
      frames.forEach((f,i)=>{
       const tile=task(ui.btn('Frame '+(i+1)+' at '+clock(f.time),null,()=>{
        s.selectedFrameIdx=i;
        const cNow=ui.clip(s.clipId);
        if(cNow&&asset.kind==='video'){
         const targetF=Math.round(cNow.at+(Number(f.time)-(cNow.src||0))*ui.fps()/(cNow.speed??1));
         ui.showAt(Math.max(cNow.at,Math.min(Math.max(cNow.at,movieModel.end(cNow)-1),targetF)),true);
        }
        draw();
       },'','thumbs-tile'+(s.selectedFrameIdx===i?' active':'')),'pick-frame-'+i);
       const img=ui.el('img');img.alt='Frame '+(i+1);img.draggable=false;
       tile.replaceChildren(img,ui.el('span','thumbs-time',clock(f.time)));
       grid.append(tile);
       loadLookImage(img,pickJob.id,f.index,1);
      });
      wrap.append(grid);

      const sel=frames[s.selectedFrameIdx];
      if(sel){
       const card=ui.el('div','thumbs-card');
       const head=ui.el('div','thumbs-card-head');
       head.append(ui.el('strong','','Frame '+(s.selectedFrameIdx+1)),ui.el('span','thumbs-badge',sel.width+'×'+sel.height));
       card.append(head);
       const metrics=ui.el('div','thumbs-metrics');
       metrics.append(metricRow('Score',Math.round((sel.score||0)*100)+'%'));
       metrics.append(metricRow('Eyes',sel.eyes||'unsure'));
       metrics.append(metricRow('Faces',sel.faces==null?'Unchecked':String(sel.faces)));
       card.append(metrics);
       if(sel.why)card.append(ui.el('p','tool-line small',sel.why));
       card.append(ui.row(
        task(ui.btn('Design with frame','media',()=>{
         s.usePicked={jobId:pickJob.id,frameIndex:sel.index,time:sel.time,picId:sel.id||''};
         s.consentChoice='';
         s.tab='design';
         draw();
        },'Design with frame','commit'),'use-frame-for-design'),
        task(ui.btn('Save frame PNG','export',()=>saveFile(pickJob.id,sel.index),'Save PNG'),'save-frame'),
       ));
       wrap.append(card);
      }

      if(r.notes?.length){
       const ul=ui.el('ul','tool-list');
       for(const n of r.notes)ul.append(ui.el('li','',n));
       wrap.append(ul);
      }
      if(r.people)wrap.append(ui.el('p','tool-line small',r.people));
     }
    }else{
     // Design art tab.
     const form=ui.el('div','thumbs-form');
     const srcLabel=s.usePicked?'Picked frame · '+clock(s.usePicked.time):(asset.kind==='video'?'Playhead · '+clock(playheadSec()):asset.name);
     const srcLine=ui.el('div','thumbs-source-line');
     srcLine.append(ui.el('small','muted','Source'),ui.el('strong','',srcLabel));
     form.append(srcLine);

     const tIn=task(ui.el('input'),'thumbs-title');
     tIn.type='text';tIn.maxLength=120;tIn.placeholder='Short punchy title';tIn.value=s.title;
     tIn.oninput=()=>{s.title=tIn.value;};
     form.append(ui.field('Title',tIn));

     const fBox=ui.el('div','thumbs-formats');
     for(const [k,label] of FORMATS){
      const fl=ui.el('label','tool-place'),cb=task(ui.el('input'),'fmt-'+k);
      cb.type='checkbox';cb.checked=!!s.formats[k];
      cb.onchange=()=>{s.formats[k]=cb.checked;draw();};
      fl.append(cb,ui.el('span','',label));fBox.append(fl);
     }
     form.append(fBox);

     const more=ui.el('details','tool-more');more.append(ui.el('summary','','Options'));
     const stIn=ui.el('input');stIn.type='text';stIn.maxLength=80;stIn.placeholder='Optional shorter wording';stIn.value=s.shortTitle;
     stIn.oninput=()=>{s.shortTitle=stIn.value;};
     more.append(ui.field('Short title',stIn));
     more.append(ui.field('Typeface',ui.choice('Typeface',[['','Auto'],...TYPEFACES],s.typeface,v=>{s.typeface=v;draw();})));
     const acIn=ui.el('input');acIn.type='color';acIn.value=/^#[0-9a-f]{6}$/i.test(s.accentColor)?s.accentColor:'#FFD400';
     acIn.onchange=()=>{s.accentColor=acIn.value;};
     more.append(ui.field('Accent',acIn));
     form.append(more);

     // Explicit likeness approval block.
     const qNeed=designJob?.result?.status==='needs_approval'?designJob.result.questions?.[0]:null;
     const cBox=ui.el('div','thumbs-consent'+(qNeed?' warn':''));
     cBox.append(ui.el('strong','',qNeed?'Approval needed before generating':'Likeness approval'));
     if(qNeed)cBox.append(ui.el('p','tool-line small',qNeed.question));
     const cSel=task(ui.choice('Likeness approval',[
      ['','Choose…'],
      ['nobody','No recognizable person'],
      ['approved','Approved real person(s)'],
      ['not_real','Not a real person / character'],
     ],s.consentChoice,v=>{s.consentChoice=v;draw();}),'thumbs-consent');
     cBox.append(cSel);
     if(s.consentChoice==='approved'){
      const nIn=task(ui.el('input'),'thumbs-names');nIn.type='text';nIn.placeholder='Names (comma-separated)';nIn.value=s.consentNames;
      nIn.oninput=()=>{s.consentNames=nIn.value;};
      cBox.append(nIn);
     }
     if(s.consentChoice==='approved'||s.consentChoice==='not_real'){
      const byIn=task(ui.el('input'),'thumbs-approver');byIn.type='text';byIn.placeholder='Who approved / confirmed';byIn.value=s.consentApprover;
      byIn.oninput=()=>{s.consentApprover=byIn.value;};
      cBox.append(byIn);
     }
     form.append(cBox);
     wrap.append(form);

     if(designBusy){
      drawBusy();
     }else{
      const hasMade=designJob?.result?.status&&designJob.result.status!=='needs_approval';
      const go=task(ui.btn('Generate thumbnails','media',()=>{
       try{return runDesign(designJob);}catch(e){s.editErr=String(e.message||e);draw();}
      },hasMade?'Regenerate':'Generate thumbnails',hasMade?'':'commit'),'design-thumbs');
      go.disabled=!isVisualClip(clip,asset);
      const actRow=ui.row(go);
      if(s.undoAt===ui.revision())actRow.append(task(ui.btn('Undo','back',()=>{ui.undo();draw();},'Undo'),'undo-thumbs'));
      wrap.append(actRow);
     }

     if(!designBusy&&(startErr||designLast&&designLast!==designJob&&designLast.status!=='done')){
      const text=startErr||(designLast.status==='cancelled'?'Cancelled. Nothing was changed.':designLast.error||'Could not design thumbnails.');
      const p=ui.el('p','tool-line strong',text);ui.attr(p,'role','status');wrap.append(p);
     }
     if(s.editErr){
      const p=ui.el('p','tool-line strong',s.editErr);ui.attr(p,'role','status');wrap.append(p);
     }

     if(designJob&&!designBusy&&designJob.result?.designs?.length){
      const r=designJob.result,list=r.designs;
      if(!s.selectedDesignName||!list.some(d=>d.name===s.selectedDesignName)){
       s.selectedDesignName=list[0].name;
      }
      const dCard=ui.el('div','thumbs-card');
      const dHead=ui.el('div','thumbs-card-head');
      dHead.append(ui.el('span','thumbs-badge'+(r.ready>0?'':' warn'),r.ready+'/'+list.length+' ready'));
      const cmpBtn=task(ui.btn('Compare sheet',null,()=>{s.showCompare=!s.showCompare;draw();},s.showCompare?'Show design':'Compare'), 'thumbs-compare');
      dHead.append(cmpBtn);
      dCard.append(dHead);

      if(s.showCompare&&r.compare_index!=null){
       const cImg=ui.el('img','thumbs-preview');cImg.alt='Thumbnail comparison sheet';
       dCard.append(cImg);
       loadLookImage(cImg,designJob.id,r.compare_index,1);
      }else{
       const strip=ui.el('div','thumbs-grid');
       for(const d of list){
        const tile=task(ui.btn(d.layout+' '+d.format,null,()=>{
         s.selectedDesignName=d.name;s.editDraft={};s.editErr='';draw();
        },'','thumbs-tile'+(s.selectedDesignName===d.name?' active':'')),'design-'+d.name);
        const im=ui.el('img');im.alt=d.layout+' thumbnail';im.draggable=false;
        tile.replaceChildren(im,ui.el('span','thumbs-time',d.layout));
        strip.append(tile);
        loadLookImage(im,designJob.id,d.jpg_index,d.revision||1);
       }
       dCard.append(strip);

       const cur=list.find(d=>d.name===s.selectedDesignName)||list[0];
       const big=ui.el('img','thumbs-preview');big.alt=cur.layout+' preview';
       dCard.append(big);
       loadLookImage(big,designJob.id,cur.jpg_index,cur.revision||1);

       const metrics=ui.el('div','thumbs-metrics');
       metrics.append(metricRow('Size',cur.width+'×'+cur.height));
       metrics.append(metricRow('JPEG',formatBytes(cur.jpg_bytes)));
       metrics.append(metricRow('PNG',formatBytes(cur.png_bytes)+(cur.png_fits?'':' · over 2 MB')));
       metrics.append(metricRow('Rev','v'+(cur.revision||1)));
       dCard.append(metrics);

       if(cur.problems?.length){
        const ul=ui.el('ul','tool-list');for(const p of cur.problems)ul.append(ui.el('li','',p));dCard.append(ul);
       }
       if(cur.cautions?.length){
        const ul=ui.el('ul','tool-list');for(const cMsg of cur.cautions)ul.append(ui.el('li','',cMsg));dCard.append(ul);
       }
       if(cur.promise)dCard.append(ui.el('p','tool-line small',cur.promise));

       // Quick edit & re-render section.
       const tl=cur.editable?.text_layer;
       if(tl){
        const edBox=ui.el('div','thumbs-edit');
        const eTitle=task(ui.el('input'),'edit-title');eTitle.type='text';eTitle.maxLength=200;
        eTitle.value=s.editDraft.text??tl.text??'';
        eTitle.oninput=()=>{s.editDraft.text=eTitle.value;};
        edBox.append(ui.field('Title text',eTitle));
        const eTf=task(ui.choice('Edit typeface',TYPEFACES,s.editDraft.typeface??tl.typeface??'solid',v=>{s.editDraft.typeface=v;}),'edit-typeface');
        const eAl=task(ui.choice('Edit align',ALIGNS,s.editDraft.align??tl.align??'center',v=>{s.editDraft.align=v;}),'edit-align');
        edBox.append(ui.field('Typeface',eTf),ui.field('Align',eAl));
        const eCapLbl=ui.el('label','tool-place'),eCap=task(ui.el('input'),'edit-caps');
        eCap.type='checkbox';eCap.checked=s.editDraft.capitals??!!tl.capitals;
        eCap.onchange=()=>{s.editDraft.capitals=eCap.checked;};
        eCapLbl.append(eCap,ui.el('span','','All capitals'));edBox.append(eCapLbl);
        const rrBtn=task(ui.btn('Re-render thumbnail','redo',()=>runRerender(designJob,cur),s.editBusy?'Rendering…':'Re-render','commit'),'rerender-thumb');
        rrBtn.disabled=s.editBusy;
        edBox.append(ui.row(rrBtn));
        dCard.append(edBox);
       }

       dCard.append(ui.row(
        task(ui.btn('Save JPEG','export',()=>saveFile(designJob.id,cur.jpg_index),'Save JPEG'),'save-thumb-jpg'),
        task(ui.btn('Save PNG','export',()=>saveFile(designJob.id,cur.png_index),'Save PNG'),'save-thumb-png'),
       ));
       dCard.append(ui.row(task(ui.btn('Add thumbnail to movie','new',()=>addToMovie(designJob.id,cur.png_index),'Add to movie'),'add-thumb-to-movie')));
      }
      wrap.append(dCard);
     }
    }

    if(held)((key&&wrap.querySelector('[data-task="'+key+'"]'))||wrap.querySelector('button:not([hidden]):not(:disabled)'))?.focus({preventScroll:true});
    else if(first)wrap.parentElement.scrollTop=0;
   }

   if(s.line){
    const tool=activeTool();
    const p=T.progress(tool,s.assetId);
    if(s.line.textContent!==p.line)s.line.textContent=p.line;
    s.time.textContent=p.time;s.time.hidden=!p.time;
    s.goFront.hidden=!p.front;
    s.meter.hidden=p.value==null;if(p.value!=null)s.meter.value=p.value;
   }
  };

  s.draw=draw;
  ui.panel('thumbs-assist','Thumbnails',wrap,cleanup);
  draw();
  T.look().then(()=>{if(session===s)draw();}).catch(()=>{});
 }

 function openHere(tab='pick'){
  const list=[ui.selected(),...ui.under()].filter(Boolean);
  const c=list.find(x=>isVisualClip(x,ui.media(x)));
  if(!c)throw Error('Select a video or image clip on the timeline first.');
  ui.select(c.id);
  return open(c.id,tab);
 }

 const shows=(subject,tool)=>!!(session?.wrap.isConnected&&session.assetId===subject&&[PICK_TOOL,DESIGN_TOOL].includes(tool));
 const draw=()=>{session?.draw?.();};
 const edited=()=>{session?.draw?.();};
 const reset=()=>{session=null;clearBlobs();};
 const keys=()=>false;

 return {install,open,openHere,shows,draw,edited,reset,keys,model};
})();
if(typeof module!=='undefined'&&module.exports)module.exports=thumbsAssist;
