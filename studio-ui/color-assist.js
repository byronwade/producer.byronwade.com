'use strict';
// Auto color correction, shot matching, and reference looks in the right column.
// Every proposal previews live on the movie canvas and changes nothing until Apply.
const colorAssist=(()=>{
 const M=typeof movieModel!=='undefined'?movieModel:null;
 const DEFAULT_GRADE={exposure:0,contrast:0,saturation:0,temperature:0,tint:0,look:'neutral'};
 const SLIDERS=[
  ['exposure','Exposure',-2,2],
  ['contrast','Contrast',-1,1],
  ['temperature','Temperature',-1,1],
  ['tint','Tint',-1,1],
  ['saturation','Saturation',-1,2],
 ];
 const TOOLS={auto:'auto-color',match:'match-color',look:'copy-look'};
 const MODE_LABELS={auto:'Auto fix',match:'Match shot',look:'Copy look'};
 const ANALYZE_LABELS={auto:'Analyze clip',match:'Match shot',look:'Read look'};
 const APPLY_LABELS={auto:'Apply auto color',match:'Apply shot match',look:'Apply look'};
 const PART_LABELS=[
  ['exposure','Exposure'],
  ['white_balance','White balance'],
  ['contrast','Contrast'],
  ['saturation','Saturation'],
 ];
 const LOOK_LABELS={neutral:'Neutral',warm:'Warm',cool:'Cool'};
 const LIGHT_LABELS={
  even:'Even light',
  unknown:'No neutral reference',
  sunset:'Warm sunset light',
  colored:'Colored light',
  mixed:'Mixed lighting',
 };
 const VISUAL_KINDS=['video','image'];

 const round2=v=>{const r=Math.round((Number(v)||0)*100)/100;return r===0?0:r;};
 const fmt=v=>(v>0?'+':'')+round2(v).toFixed(2);
 const fmtPct=v=>round2(v).toFixed(1)+'%';
 const clock=s=>{const n=Math.max(0,Number(s)||0),m=Math.floor(n/60);return m+':'+(n%60).toFixed(1).padStart(4,'0');};
 const normGrade=g=>{
  if(!g||typeof g!=='object')return {...DEFAULT_GRADE};
  const look=['neutral','warm','cool'].includes(g.look)?g.look:'neutral';
  return {
   exposure:round2(g.exposure),
   contrast:round2(g.contrast),
   saturation:round2(g.saturation),
   temperature:round2(g.temperature),
   tint:round2(g.tint),
   look,
  };
 };
 const gradeOf=clip=>{
  if(!clip?.grade)return null;
  const g=normGrade(clip.grade);
  return Object.keys(DEFAULT_GRADE).every(k=>g[k]===DEFAULT_GRADE[k])?null:g;
 };
 const isVisualAsset=a=>!!a&&!a.offline&&VISUAL_KINDS.includes(a.kind);
 const isVisualClip=(c,a)=>!!c&&['video','image'].includes(c.kind)&&isVisualAsset(a);

 // Source seconds represented by this timeline placement. Held frames and stills omit trim.
 function trimOf(clip,asset,fps){
  if(!clip||!asset||asset.kind==='image'||clip.kind==='image')return {};
  const speed=clip.speed??1;
  if(!(speed>0)||!(fps>0))return {};
  const start=Math.max(0,Number(clip.src)||0);
  const span=(Number(clip.n)||0)*speed/fps;
  if(!(span>0.01))return {};
  const dur=Number(asset.duration)||0;
  const rawEnd=start+span;
  const end=dur>0?Math.min(dur,rawEnd):rawEnd;
  if(!(end>start+0.01))return {};
  return {start:round2(start),end:round2(end)};
 }

 function changedSliders(before,after){
  const b=normGrade(before),a=normGrade(after),rows=[];
  for(const [key,label] of SLIDERS){
   rows.push({key,label,before:b[key],after:a[key],changed:Math.abs(a[key]-b[key])>=0.005,text:fmt(a[key]),from:fmt(b[key])});
  }
  rows.push({
   key:'look',label:'Look',before:b.look,after:a.look,changed:a.look!==b.look,
   text:LOOK_LABELS[a.look]||a.look,from:LOOK_LABELS[b.look]||b.look,
  });
  return rows;
 }

 function clipLabel(c,a){return c?.name||a?.name||(c?.kind==='image'?'Image':'Clip');}

 // Candidate references: other visual timeline clips first, then remaining visual library assets.
 function referenceChoices(data,clipId,assetsMap,fps){
  const out=[],usedAssets=new Set(),list=data?.clips||[];
  const getAsset=id=>assetsMap instanceof Map?assetsMap.get(id):assetsMap?.[id];
  const selfClip=list.find(c=>c.id===clipId);
  if(selfClip?.asset)usedAssets.add(selfClip.asset);
  for(const c of list){
   if(c.id===clipId)continue;
   const a=getAsset(c.asset);
   if(!isVisualClip(c,a))continue;
   usedAssets.add(a.id);
   const trim=trimOf(c,a,fps),tc=fps>0?clock(c.at/fps):'';
   out.push({
    key:'clip:'+c.id,
    clipId:c.id,
    assetId:a.id,
    label:clipLabel(c,a)+(tc?' · '+tc:''),
    kind:a.kind,
    start:trim.start??null,
    end:trim.end??null,
    grade:gradeOf(c),
   });
  }
  const allAssets=assetsMap instanceof Map?[...assetsMap.values()]:Object.values(assetsMap||{});
  for(const a of allAssets){
   if(!isVisualAsset(a)||usedAssets.has(a.id))continue;
   out.push({
    key:'asset:'+a.id,
    clipId:null,
    assetId:a.id,
    label:(a.name||'Media')+(a.kind==='image'?' · Still':' · Library'),
    kind:a.kind,
    start:null,
    end:null,
    grade:null,
   });
  }
  return out;
 }

 function mediaPayload(a){
  return {id:a.id,grant:a.grant||'',size:a.size??null,modified:a.modified||null};
 }

 function buildRequest(mode,clip,asset,fps,opts={},refChoice=null,refAsset=null){
  const tool=TOOLS[mode];
  if(!tool)throw Error('Choose a color mode.');
  if(!isVisualClip(clip,asset))throw Error('Choose a video or image clip on the timeline.');
  const trim=trimOf(clip,asset,fps);
  const strength=round2(Math.max(0,Math.min(1,opts.strength??(mode==='look'?0.8:1))));
  const settings={strength,...trim};
  if(mode==='auto'){
   settings.white_balance=['auto','keep','neutral'].includes(opts.white_balance)?opts.white_balance:'auto';
   settings.exposure=opts.exposure!==false;
   if(Array.isArray(opts.gray)&&opts.gray.length===4)settings.gray=opts.gray.map(n=>Number(Number(n).toFixed(4)));
   if(opts.manual&&Object.keys(opts.manual).length)settings.manual=opts.manual;
   return {tool,media:mediaPayload(asset),settings};
  }
  if(!refChoice||!isVisualAsset(refAsset))throw Error('Choose a reference video or image first.');
  if(refChoice.start!=null)settings.reference_start=refChoice.start;
  if(refChoice.end!=null)settings.reference_end=refChoice.end;
  if(refChoice.grade)settings.reference_grade=refChoice.grade;
  if(mode==='match'){
   const parts=(opts.parts||PART_LABELS.map(p=>p[0])).filter((p,i,arr)=>PART_LABELS.some(x=>x[0]===p)&&arr.indexOf(p)===i);
   if(!parts.length)throw Error('Choose at least one part to match.');
   settings.parts=parts;
   settings.cast=opts.cast==='match'?'match':'respect';
   if(opts.manual&&Object.keys(opts.manual).length)settings.manual=opts.manual;
  }else if(mode==='look'){
   const own=gradeOf(clip);
   if(own)settings.grade=own;
  }
  return {tool,media:mediaPayload(asset),reference:mediaPayload(refAsset),settings};
 }

 function stable(v){
  if(Array.isArray(v))return '['+v.map(stable).join(',')+']';
  if(v&&typeof v==='object')return '{'+Object.keys(v).sort().map(k=>JSON.stringify(k)+':'+stable(v[k])).join(',')+'}';
  return JSON.stringify(v);
 }

 function sameJob(job,mode,asset,refAsset,settings,matchesFn){
  const matchStamp=matchesFn||((src,size,mod)=>(size==null||size===src?.size)&&(!mod||String(mod)===String(src?.modified)));
  if(!job||job.tool!==TOOLS[mode]||job.subject!==asset?.id)return false;
  if(!matchStamp(job.source,asset?.size,asset?.modified))return false;
  if(mode!=='auto'){
   if(!refAsset||job.reference?.id!==refAsset.id)return false;
   if(!matchStamp(job.reference,refAsset.size,refAsset.modified))return false;
  }
  return stable(job.asked||{})===stable(settings||{});
 }

 const model={DEFAULT_GRADE,SLIDERS,PART_LABELS,TOOLS,trimOf,gradeOf,normGrade,changedSliders,referenceChoices,buildRequest,sameJob};

 // --- Live UI panel -----------------------------------------------------------
 let T=null,ui=null,session=null;
 const savedOpts={
  auto:{white_balance:'auto',exposure:true,strength:1,gray:null,locked:new Set()},
  match:{parts:['exposure','white_balance','contrast','saturation'],cast:'respect',strength:1,locked:new Set(),refKey:''},
  look:{strength:0.8,refKey:''},
 };
 const task=(b,key)=>{b.dataset.task=key;return b;};
 const openJob=j=>['queued','running'].includes(j?.status);

 function install(tools,api){T=tools;ui=api;}

 function manualFrom(clip,locked){
  const base=gradeOf(clip);
  if(!base||!locked?.size)return null;
  const out={};
  for(const k of locked)if(k in DEFAULT_GRADE)out[k]=base[k];
  return Object.keys(out).length?out:null;
 }

 function statLine(mode,result){
  const m=result?.measured||{};
  const items=[];
  if(mode==='auto'){
   if(m.exposure_stops!=null)items.push(fmt(m.exposure_stops)+' stops');
   if(m.by==='marked gray')items.push('From marked gray');
   else if(m.by==='chart')items.push('From color chart');
   else if(m.light&&LIGHT_LABELS[m.light])items.push(LIGHT_LABELS[m.light]);
   if(m.blown_percent!=null&&m.blown_percent>0)items.push(fmtPct(m.blown_percent)+' clipped white');
   if(m.black_percent!=null&&m.black_percent>0)items.push(fmtPct(m.black_percent)+' crushed black');
  }else if(mode==='match'){
   if(m.distance_before!=null&&m.distance_after!=null)items.push('Gap '+m.distance_before.toFixed(1)+' → '+m.distance_after.toFixed(1));
   if(m.shared_colors!=null)items.push(Math.round(m.shared_colors*100)+'% shared');
   if(m.exposure_stops!=null)items.push(fmt(m.exposure_stops)+' stops');
  }else if(mode==='look'){
   if(m.distance_before!=null&&m.distance_after!=null)items.push('Look gap '+m.distance_before.toFixed(1)+' → '+m.distance_after.toFixed(1));
   if(m.strength!=null)items.push(Math.round(m.strength*100)+'% strength');
  }
  return items;
 }

 function activeGradeOf(s,job){
  if(!job?.result?.grade)return null;
  if(s.useAlternate&&job.result.if_not_intended)return normGrade(job.result.if_not_intended);
  return normGrade(job.result.grade);
 }

 function buildAssetsMap(){
  const map=new Map();
  for(const a of ui.assets?.()||[])if(a?.id)map.set(a.id,a);
  return map;
 }

 function syncPreview(s){
  if(session!==s)return;
  const c=ui.clip(s.clipId);
  if(!c||!s.showCorrection){ui.previewGrade?.(null,null);return;}
  const job=currentDone(s);
  const g=job&&activeGradeOf(s,job);
  if(g)ui.previewGrade?.(s.clipId,g);
  else ui.previewGrade?.(null,null);
 }

 function currentPayload(s){
  const c=ui.clip(s.clipId),a=c&&ui.media(c);
  if(!isVisualClip(c,a))return {error:'Select a video or image clip on the timeline.'};
  const mode=s.mode,opts={...savedOpts[mode]};
  if(mode==='auto'||mode==='match'){
   const m=manualFrom(c,savedOpts[mode].locked);
   if(m)opts.manual=m;
  }
  let refChoice=null,refAsset=null;
  if(mode!=='auto'){
   const choices=referenceChoices(ui.data(),s.clipId,buildAssetsMap(),ui.fps());
   if(!choices.length)return {error:'Add a second video or image to match against.',choices};
   refChoice=choices.find(x=>x.key===savedOpts[mode].refKey)||choices[0];
   savedOpts[mode].refKey=refChoice.key;
   refAsset=ui.asset(refChoice.assetId);
   return {req:buildRequest(mode,c,a,ui.fps(),opts,refChoice,refAsset),choices,refChoice,refAsset,clip:c,asset:a};
  }
  return {req:buildRequest(mode,c,a,ui.fps(),opts),choices:[],refChoice:null,refAsset:null,clip:c,asset:a};
 }

 function matchingJobs(s){
  const p=s.lastPayload;
  if(!p?.asset)return [];
  return T.of(TOOLS[s.mode],p.asset.id).filter(j=>sameJob(j,s.mode,p.asset,p.refAsset,p.req?.settings,T.matches));
 }

 function currentDone(s){
  const list=matchingJobs(s);
  return list.findLast(j=>j.status==='done')||null;
 }

 function currentLatest(s){
  const list=matchingJobs(s);
  return list.at(-1)||null;
 }

 function cancelPick(s=session){
  if(!s)return;
  s.picking=false;
  ui.cancelPick?.();
 }

 function cleanup(){
  const s=session;
  session=null;
  if(s)cancelPick(s);
  ui?.previewGrade?.(null,null);
 }

 function open(id,initialMode='auto'){
  if(!ui||!T)return;
  const c=ui.clip(id),a=c&&ui.media(c);
  if(!isVisualClip(c,a))throw Error('Select a video or image clip on the timeline first.');
  T.keep([],T.who());
  const mode=TOOLS[initialMode]?initialMode:'auto';
  const wrap=ui.body();wrap.classList.add('tool-sheet','color-sheet');
  const s={
   wrap,clipId:id,assetId:a.id,movie:ui.movie(),mark:T.stamp(a),mode,
   picking:false,showCorrection:true,useAlternate:false,undoAt:null,drawn:'',lastPayload:null,
   line:null,meter:null,time:null,goFront:null,
  };
  session=s;

  const draw=()=>{
   if(!wrap.isConnected){if(session===s)cleanup();return;}
   if(ui.movie()!==s.movie){cleanup();ui.close();return;}
   const clip=ui.clip(s.clipId),asset=clip&&ui.media(clip);
   if(!clip||!asset||T.stamp(asset)!==s.mark){
    ui.previewGrade?.(null,null);
    wrap.replaceChildren(ui.el('p','tool-line strong','This clip changed or was removed. Open Auto color again.'));
    return;
   }
   let payload;
   try{payload=currentPayload(s);}catch(e){payload={error:String(e.message||e)};}
   s.lastPayload=payload;
   const toolId=TOOLS[s.mode];
   const working=T.busy(toolId,s.assetId);
   const activeJob=working?T.latest(toolId,s.assetId):null;
   const away=!!(activeJob&&activeJob.elsewhere&&openJob(activeJob));
   const startErr=T.problem(toolId,s.assetId);
   const done=payload.req?currentDone(s):null;
   const last=payload.req?currentLatest(s):null;
   const sig=[
    s.mode,s.picking,s.showCorrection,s.useAlternate,s.undoAt===ui.revision(),
    working,away,startErr,done?.id||'',last?.id||'',last?.status||'',
    payload.error||'',payload.refChoice?.key||'',JSON.stringify(payload.req?.settings||{}),
    JSON.stringify(clip.grade||null),
   ].join('|');
   if(s.drawn!==sig){
    const held=wrap.contains(document.activeElement)?document.activeElement:null;
    const key=held?.dataset.task,first=!s.drawn;
    s.drawn=sig;s.line=null;s.meter=null;s.time=null;s.goFront=null;
    wrap.replaceChildren();

    // 3-mode switcher
    const modes=ui.el('div','movie-segments color-modes');
    for(const m of ['auto','match','look']){
     const b=task(ui.btn(MODE_LABELS[m],null,()=>{
      cancelPick(s);s.mode=m;s.useAlternate=false;s.showCorrection=true;draw();
     },MODE_LABELS[m]),'mode-'+m);
     ui.attr(b,'aria-pressed',s.mode===m);
     modes.append(b);
    }
    wrap.append(modes);

    // Primary mode controls
    const form=ui.el('div','color-form');
    if(s.mode!=='auto'){
     const choices=payload.choices||[];
     if(!choices.length){
      form.append(ui.el('p','tool-line','Add a second video or image to match against.'));
     }else{
      const sel=task(ui.choice(s.mode==='match'?'Match to':'Reference picture',choices.map(x=>[x.key,x.label]),payload.refChoice?.key||choices[0].key,v=>{
       savedOpts[s.mode].refKey=v;s.useAlternate=false;draw();
      }),'ref-select');
      form.append(ui.field(s.mode==='match'?'Match to':'Reference',sel));
     }
    }
    const curStrength=savedOpts[s.mode].strength;
    const rangeRow=ui.el('label','movie-slider'),range=task(ui.el('input'),'strength'),out=ui.el('output');
    range.type='range';range.min=0;range.max=100;range.step=5;range.value=Math.round(curStrength*100);
    ui.attr(range,'aria-label','Strength');
    const showStrength=()=>{out.textContent=range.value+'%';ui.attr(range,'aria-valuetext',out.textContent);};
    range.oninput=()=>{showStrength();savedOpts[s.mode].strength=Number(range.value)/100;};
    range.onchange=()=>draw();
    showStrength();rangeRow.append(ui.el('span','','Strength'),range,out);
    form.append(rangeRow);

    if(s.mode==='auto'){
     const more=ui.el('details','tool-more');more.append(ui.el('summary','','Options'));
     more.append(ui.field('White balance',task(ui.choice('White balance',[
      ['auto','Auto — keep intentional light'],
      ['neutral','Force neutral white balance'],
      ['keep','Keep current white balance'],
     ],savedOpts.auto.white_balance,v=>{savedOpts.auto.white_balance=v;draw();}),'wb')));
     const expRow=ui.el('label','tool-place'),expBox=task(ui.el('input'),'exposure');
     expBox.type='checkbox';expBox.checked=savedOpts.auto.exposure;
     expBox.onchange=()=>{savedOpts.auto.exposure=expBox.checked;draw();};
     expRow.append(expBox,ui.el('span','','Adjust exposure'));more.append(expRow);

     const grayRow=ui.row();
     const pickLabel=s.picking?'Cancel pick':'Pick gray on picture';
     const pickBtn=task(ui.btn(pickLabel,'guide',()=>{
      if(s.picking){cancelPick(s);draw();return;}
      s.picking=true;draw();
      ui.pickArea?.(s.clipId,rect=>{
       s.picking=false;savedOpts.auto.gray=rect;draw();
      },()=>{s.picking=false;draw();});
     },pickLabel),'pick-gray');
     grayRow.append(pickBtn);
     if(savedOpts.auto.gray){
      grayRow.append(task(ui.btn('Clear area','close',()=>{savedOpts.auto.gray=null;draw();},'Clear area'),'clear-gray'));
      more.append(ui.el('p','tool-line small','Using a marked neutral patch for white balance.'));
     }else if(s.picking){
      more.append(ui.el('p','tool-line small','Click or drag a neutral gray or white surface on the picture. Press Esc to cancel.'));
     }
     more.append(grayRow);
     if(gradeOf(clip)){
      const locks=ui.el('div','color-checks');
      locks.append(ui.el('span','tool-line small','Keep my current sliders'));
      for(const [k,label] of [...SLIDERS.map(x=>[x[0],x[1]]),['look','Look']]){
       const l=ui.el('label','tool-place'),cb=task(ui.el('input'),'lock-'+k);
       cb.type='checkbox';cb.checked=savedOpts.auto.locked.has(k);
       cb.onchange=()=>{cb.checked?savedOpts.auto.locked.add(k):savedOpts.auto.locked.delete(k);draw();};
       l.append(cb,ui.el('span','',label));locks.append(l);
      }
      more.append(locks);
     }
     if(s.picking||savedOpts.auto.gray)more.open=true;
     form.append(more);
    }else if(s.mode==='match'){
     const more=ui.el('details','tool-more');more.append(ui.el('summary','','Options'));
     const checks=ui.el('div','color-checks');
     checks.append(ui.el('span','tool-line small','Match these parts'));
     for(const [k,label] of PART_LABELS){
      const l=ui.el('label','tool-place'),cb=task(ui.el('input'),'part-'+k);
      cb.type='checkbox';cb.checked=savedOpts.match.parts.includes(k);
      cb.onchange=()=>{
       const next=cb.checked?[...savedOpts.match.parts,k]:savedOpts.match.parts.filter(x=>x!==k);
       if(!next.length){cb.checked=true;return;}
       savedOpts.match.parts=PART_LABELS.map(x=>x[0]).filter(x=>next.includes(x));draw();
      };
      l.append(cb,ui.el('span','',label));checks.append(l);
     }
     more.append(checks);
     more.append(ui.field('Colored light',task(ui.choice('Colored light',[
      ['respect','Respect each shot’s lighting'],
      ['match','Match the color cast too'],
     ],savedOpts.match.cast,v=>{savedOpts.match.cast=v;draw();}),'cast')));
     form.append(more);
    }
    wrap.append(form);

    // Analyze button / progress
    const runAnalyze=()=>{
     cancelPick(s);s.useAlternate=false;s.showCorrection=true;
     const p=currentPayload(s);
     if(p.error)throw Error(p.error);
     return T.start(toolId,p.asset.id,p.req);
    };
    if(working){
     const box=ui.el('div','tool-busy');
     s.line=ui.el('p','tool-line strong');ui.attr(s.line,'role','status');
     s.meter=ui.el('progress');s.meter.max=1;ui.attr(s.meter,'aria-label',MODE_LABELS[s.mode]+' progress');
     s.time=ui.el('p','tool-line');
     s.goFront=ui.btn('Show it','list',()=>{const f=T.progress(toolId,s.assetId).front;if(f)return T.reveal(f);},'Show it');
     const busyRow=ui.row();
     if(!away)busyRow.append(task(ui.btn('Cancel','close',()=>T.stop(toolId,s.assetId),'Cancel'),'stop'));
     busyRow.append(s.goFront);
     box.append(s.line,s.meter,s.time,busyRow,ui.el('p','tool-line small','You can close this and keep editing.'));
     wrap.append(box);
    }else{
     const goLabel=done?'Analyze again':ANALYZE_LABELS[s.mode];
     const goBtn=task(ui.btn(goLabel,'controls',runAnalyze,goLabel,done?'':'commit'),'analyze');
     goBtn.disabled=!payload.req;
     const row=ui.row(goBtn);
     if(s.undoAt===ui.revision())row.append(task(ui.btn('Undo','back',()=>{ui.undo();draw();},'Undo'),'undo'));
     wrap.append(row);
    }

    // Error / cancelled notice
    if(!working&&(startErr||last&&last!==done&&last.status!=='done')){
     const text=startErr||(last.status==='cancelled'?'Cancelled. Nothing was changed.':last.error||'This did not finish.');
     const p=ui.el('p','tool-line strong',text);ui.attr(p,'role','status');wrap.append(p);
     if(last?.detail&&!startErr){
      const d=ui.el('details','tool-more');d.append(ui.el('summary','','Details'),ui.el('p','muted',last.detail));wrap.append(d);
     }
    }

    // Review card (live canvas preview, deltas, warnings, Apply)
    if(done&&!working){
     const card=ui.el('div','color-card');
     const chosen=activeGradeOf(s,done);
     const stats=statLine(s.mode,done.result);
     if(stats.length){
      const line=ui.el('p','color-stats');
      for(const part of stats)line.append(ui.el('span','',part));
      card.append(line);
     }

     if(done.result.if_not_intended){
      const altLabel=s.useAlternate?'Keeping neutral balance':'Use neutral balance instead';
      const alt=task(ui.btn(altLabel,'controls',()=>{
       s.useAlternate=!s.useAlternate;draw();
      },altLabel),'overrule');
      ui.attr(alt,'aria-pressed',s.useAlternate);
      card.append(alt);
     }

     const deltas=ui.el('div','color-deltas');
     const deltaRows=changedSliders(clip.grade,chosen);
     const alreadyApplied=deltaRows.every(r=>!r.changed);
     for(const rowItem of deltaRows){
      const el=ui.el('div','color-delta'+(rowItem.changed?' changed':''));
      el.append(ui.el('span','color-delta-name',rowItem.label),ui.el('span','color-delta-val',rowItem.changed?rowItem.from+' → '+rowItem.text:rowItem.text));
      deltas.append(el);
     }
     card.append(deltas);

     const warns=done.result.warnings||[];
     if(warns.length){
      const ul=ui.el('ul','tool-list found');
      for(const w of warns)ul.append(ui.el('li','',w.message));
      card.append(ul);
     }

     const applyBtn=task(ui.btn(alreadyApplied?'Applied':'Apply grade','check',()=>{
      if(ui.movie()!==s.movie)throw Error('This movie changed. Open Auto color again.');
      const cur=ui.clip(s.clipId),curAsset=cur&&ui.media(cur);
      if(!cur||!curAsset||T.stamp(curAsset)!==s.mark)throw Error('This clip changed. Analyze it again.');
      ui.previewGrade?.(null,null);
      ui.edit(APPLY_LABELS[s.mode],d=>M.grade(d,s.clipId,chosen));
      s.undoAt=ui.revision();s.showCorrection=false;
      draw();
     },alreadyApplied?'Applied':'Apply grade',alreadyApplied?'':'commit'),'apply');
     applyBtn.disabled=alreadyApplied;

     const actions=ui.el('div','color-actions');
     const primaryRow=ui.row(applyBtn);
     if(!alreadyApplied){
      const toggleLabel=s.showCorrection?'Show original':'Show correction';
      const toggleBtn=task(ui.btn(toggleLabel,'guide',()=>{
       s.showCorrection=!s.showCorrection;draw();
      },toggleLabel),'compare');
      ui.attr(toggleBtn,'aria-pressed',!s.showCorrection);
      primaryRow.append(toggleBtn);
     }
     actions.append(primaryRow);

     const slidersBtn=task(ui.btn('Open Color sliders','controls',()=>{
      ui.previewGrade?.(null,null);ui.openColor?.(s.clipId);
     },'Open Color sliders'),'open-color');
     const scopesBtn=task(ui.btn('Video scopes','guide',()=>{
      if(typeof scopesDesk!=='undefined')scopesDesk.toggle();
     },'Video scopes'),'scopes');
     scopesBtn.dataset.scopesToggle='1';
     ui.attr(scopesBtn,'aria-pressed',typeof scopesDesk!=='undefined'&&scopesDesk.isOpen());
     actions.append(ui.row(slidersBtn,scopesBtn));

     card.append(actions);
     wrap.append(card);
    }

    syncPreview(s);
    if(held)((key&&wrap.querySelector('[data-task="'+key+'"]'))||wrap.querySelector('button:not([hidden]):not(:disabled)'))?.focus({preventScroll:true});
    else if(first)wrap.parentElement.scrollTop=0;
   }
   if(s.line){
    const p=away?{line:'Another Studio window is working on this.',time:'',value:null,front:null}:T.progress(toolId,s.assetId);
    if(s.line.textContent!==p.line)s.line.textContent=p.line;
    s.time.textContent=p.time;s.time.hidden=!p.time;
    s.goFront.hidden=!p.front;
    s.meter.hidden=p.value==null;if(p.value!=null)s.meter.value=p.value;
   }
  };

  s.draw=draw;
  ui.panel('color-assist','Color · '+clipLabel(c,a),wrap,cleanup);
  draw();
  T.look().then(()=>{if(session===s)draw();}).catch(()=>{});
 }

 function openHere(mode='auto'){
  const list=[ui.selected(),...ui.under()].filter(Boolean);
  const c=list.find(x=>isVisualClip(x,ui.media(x)));
  if(!c)throw Error('Select a video or image clip on the timeline first.');
  ui.select(c.id);
  return open(c.id,mode);
 }

 const shows=subject=>!!(session?.wrap.isConnected&&session.assetId===subject);
 const draw=()=>{session?.draw?.();};
 const edited=()=>{session?.draw?.();};
 const reset=()=>{if(session){cleanup();}};
 const keys=e=>{if(session?.picking&&e.key==='Escape'){cancelPick(session);session.draw?.();return true;}return false;};

 return {install,open,openHere,shows,draw,edited,reset,keys,model};
})();
if(typeof module!=='undefined'&&module.exports)module.exports=colorAssist;
