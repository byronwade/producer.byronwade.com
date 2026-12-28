'use strict';
// HDR & wide-color inspection, 10-bit professional mastering with verifiable manifest/CSV,
// and watermarked/timecoded SDR review copies via media-master.
// Zero innerHTML. Originals are never modified.
const masterAssist=(()=>{
 const TOOLS={inspect:'master-inspect',build:'master-build',review:'master-review'};
 const FORMATS=[
  ['prores-422','ProRes 422 (10-bit)'],
  ['prores-hq','ProRes 422 HQ (10-bit)'],
  ['prores-4444','ProRes 4444'],
  ['dnxhr-hqx','DNxHR HQX (10-bit)'],
  ['dnxhr-444','DNxHR 444'],
  ['hevc','HEVC (10-bit)'],
  ['av1','AV1 (10-bit)'],
 ];
 const TARGET_COLORS=[
  ['keep','Keep source'],
  ['bt709','BT.709 (SDR)'],
  ['display-p3','Display P3'],
  ['bt2020-sdr','BT.2020 (SDR)'],
  ['bt2020-pq','BT.2020 PQ (HDR)'],
  ['bt2020-hlg','BT.2020 HLG (HDR)'],
  ['p3-d65-pq','P3-D65 PQ (HDR)'],
 ];
 const SOURCE_COLORS=[
  ['','Auto (from file tags)'],
  ['bt709','BT.709'],
  ['display-p3','Display P3'],
  ['bt2020-sdr','BT.2020 SDR'],
  ['bt2020-pq','BT.2020 PQ'],
  ['bt2020-hlg','BT.2020 HLG'],
  ['p3-d65-pq','P3-D65 PQ'],
  ['srgb','sRGB'],
  ['bt601-525','BT.601 (525)'],
  ['bt601-625','BT.601 (625)'],
 ];
 const REVIEW_HEIGHTS=[
  ['360','360p'],
  ['540','540p'],
  ['720','720p'],
  ['1080','1080p'],
 ];
 const AUDIO_TARGETS=[
  ['off','Off (keep levels)'],
  ['-14','-14 LUFS (web)'],
  ['-16','-16 LUFS (podcast)'],
  ['-24','-24 LUFS (broadcast)'],
 ];
 const COLOR_LABELS={
  bt709:'BT.709',
  'display-p3':'Display P3',
  'bt2020-sdr':'BT.2020 SDR',
  'bt2020-pq':'BT.2020 PQ',
  'bt2020-hlg':'BT.2020 HLG',
  'p3-d65-pq':'P3-D65 PQ',
  srgb:'sRGB',
  'bt601-525':'BT.601 (525)',
  'bt601-625':'BT.601 (625)',
 };
 const clamp=(n,lo,hi)=>Math.max(lo,Math.min(hi,n));
 const colorLabel=c=>COLOR_LABELS[c]||String(c||'Unknown');
 const isLossyCodec=fmt=>fmt==='hevc'||fmt==='av1';
 const isHdrTarget=color=>color==='bt2020-pq'||color==='bt2020-hlg'||color==='p3-d65-pq';
 const mediaPayload=a=>({id:a.id,grant:a.grant||'',size:a.size??null,modified:a.modified||null});
 const isVideoClip=(c,a)=>!!c&&c.kind==='video'&&!!a&&!a.offline&&a.kind==='video';
 const fmtNits=v=>{const n=Number(v);return Number.isFinite(n)?Math.round(n)+' nit':'—';};
 const fmtPct=v=>{const n=Number(v);return Number.isFinite(n)?n.toFixed(1)+'%':'—';};

 function sanitizeName(raw){
  const s=String(raw||'').trim().replace(/[^A-Za-z0-9_-]+/g,'_').replace(/^_+|_+$/g,'').slice(0,64);
  if(!s)return 'master';
  const low=s.toLowerCase();
  if(['con','prn','aux','nul'].includes(low)||/^(com|lpt)\d$/.test(low))return 'master';
  return s;
 }

 function buildInspectSettings(opts={}){
  const out={};
  const sc=String(opts.source_color||'').trim();
  if(sc&&SOURCE_COLORS.some(([k])=>k===sc))out.source_color=sc;
  const sdr=Number(opts.sdr_white);
  if(opts.sdr_white!==''&&opts.sdr_white!=null&&Number.isFinite(sdr))out.sdr_white=clamp(sdr,80,480);
  const hlg=Number(opts.hlg_peak);
  if(opts.hlg_peak!==''&&opts.hlg_peak!=null&&Number.isFinite(hlg))out.hlg_peak=clamp(hlg,400,2000);
  return out;
 }

 function buildMasterSettings(opts={}){
  const format=FORMATS.some(([k])=>k===opts.format)?opts.format:'prores-hq';
  const color=TARGET_COLORS.some(([k])=>k===opts.color)?opts.color:'keep';
  const out={format,color,name:sanitizeName(opts.name)};
  const tc=String(opts.start_timecode||'').trim();
  if(tc)out.start_timecode=tc;
  const sc=String(opts.source_color||'').trim();
  if(sc&&SOURCE_COLORS.some(([k])=>k===sc))out.source_color=sc;
  const sdr=Number(opts.sdr_white);
  if(opts.sdr_white!==''&&opts.sdr_white!=null&&Number.isFinite(sdr))out.sdr_white=clamp(sdr,80,480);
  if(opts.highlights==='roll-off'||opts.highlights==='clip')out.highlights=opts.highlights;
  if(opts.out_of_range_color==='soft'||opts.out_of_range_color==='clip')out.out_of_range_color=opts.out_of_range_color;
  if(isLossyCodec(format)&&opts.quality!==''&&opts.quality!=null&&Number.isFinite(Number(opts.quality))){
   out.quality=clamp(Number(opts.quality),0,51);
  }
  if(isHdrTarget(color)&&opts.max_nits!==''&&opts.max_nits!=null&&Number.isFinite(Number(opts.max_nits))){
   out.max_nits=clamp(Number(opts.max_nits),100,10000);
  }
  const lufsRaw=opts.audio_lufs;
  if(lufsRaw&&lufsRaw!=='off'&&Number.isFinite(Number(lufsRaw))){
   out.audio={target_lufs:clamp(Number(lufsRaw),-60,-5)};
  }
  return out;
 }

 function buildReviewSettings(opts={}){
  const out={timecode:opts.timecode!==false};
  const wm=String(opts.watermark||'').trim();
  if(wm){
   if(wm.length>80||/[\x00-\x1f\x7f]/.test(wm))throw Error('Keep the watermark to one line of up to 80 characters.');
   out.watermark=wm;
  }
  const tc=String(opts.start_timecode||'').trim();
  if(tc)out.start_timecode=tc;
  const h=Number(opts.height);
  if(opts.height!==''&&opts.height!=null&&Number.isFinite(h))out.height=Math.round(clamp(h,144,2160));
  const op=Number(opts.opacity);
  if(opts.opacity!==''&&opts.opacity!=null&&Number.isFinite(op))out.opacity=Math.round(clamp(op,0.05,1)*100)/100;
  const sc=String(opts.source_color||'').trim();
  if(sc&&SOURCE_COLORS.some(([k])=>k===sc))out.source_color=sc;
  if(opts.highlights==='roll-off'||opts.highlights==='clip')out.highlights=opts.highlights;
  if(opts.out_of_range_color==='soft'||opts.out_of_range_color==='clip')out.out_of_range_color=opts.out_of_range_color;
  return out;
 }

 function histogramBars(result){
  const pct=result?.histogram?.percent;
  if(!Array.isArray(pct)||!pct.length)return [];
  const nums=pct.slice(0,64).map(v=>{const n=Number(v);return Number.isFinite(n)&&n>0?n:0;});
  while(nums.length<64)nums.push(0);
  const mx=Math.max(...nums,0);
  if(mx<=0)return nums.map(()=>0);
  return nums.map(v=>Math.round(clamp((v/mx)*100,0,100)));
 }

 const model={
  TOOLS,FORMATS,TARGET_COLORS,SOURCE_COLORS,REVIEW_HEIGHTS,AUDIO_TARGETS,
  isVideoClip,colorLabel,sanitizeName,buildInspectSettings,buildMasterSettings,
  buildReviewSettings,histogramBars,
 };

 // --- Live UI panel -----------------------------------------------------------
 let T=null,ui=null,session=null;
 const task=(b,key)=>{b.dataset.task=key;return b;};
 const openJob=j=>['queued','running'].includes(j?.status);
 const savedInspect={source_color:'',sdr_white:'203'};
 const savedBuild={format:'prores-hq',color:'keep',highlights:'roll-off',out_of_range_color:'soft',name:'master',start_timecode:'',quality:'18',audio_lufs:'off'};
 const savedReview={watermark:'',timecode:true,start_timecode:'',height:'540',opacity:'0.5'};

 function install(shared,bridge){T=shared;ui=bridge;}
 function shows(subject,tool){return !!(session?.wrap.isConnected&&session.assetId===subject&&(!tool||Object.values(TOOLS).includes(tool)));}
 function metric(label,value){
  const cell=ui.el('div','master-metric');
  cell.append(ui.el('small','',label),ui.el('strong','',String(value)));
  return cell;
 }
 function badge(kind,text){return ui.el('span','master-badge '+(kind||''),text);}

 function openHere(initialTab='inspect'){
  const pick=[ui.selected(),...ui.under()].filter(Boolean).find(c=>isVideoClip(c,ui.media(c)))
   ||(ui.data()?.clips||[]).find(c=>isVideoClip(c,ui.media(c)));
  if(!pick)throw Error('Select a video clip on the timeline first.');
  return open(pick.id,initialTab);
 }

 function open(id=null,initialTab='inspect'){
  if(!T||!ui)return;
  T.alone();
  const pick=id?ui.clip(id):[ui.selected(),...ui.under()].filter(Boolean).find(c=>isVideoClip(c,ui.media(c)))
   ||(ui.data()?.clips||[]).find(c=>isVideoClip(c,ui.media(c)));
  const a=pick&&ui.media(pick);
  if(!isVideoClip(pick,a))throw Error('Select a video clip on the timeline first.');

  const wrap=ui.body();wrap.classList.add('tool-sheet','master-sheet');
  const s={
   wrap,
   tab:['inspect','build','review'].includes(initialTab)?initialTab:'inspect',
   clipId:pick.id,
   assetId:a.id,
   movie:ui.movie(),
   err:'',
   verified:{},
   verifying:{},
   drawn:'',
   line:null,meter:null,time:null,goFront:null,
  };
  session=s;
  const cleanup=()=>{if(session===s)session=null;};

  const activeTool=()=>TOOLS[s.tab]||TOOLS.inspect;
  const doneOf=(tool,asset)=>asset?T.of(tool,asset.id).filter(j=>j.status==='done'&&T.matches(j.source,asset.size,asset.modified)).at(-1)||null:null;
  const lastOf=(tool,asset)=>asset?T.of(tool,asset.id).at(-1)||null:null;

  const videoClips=()=>(ui.data()?.clips||[]).filter(c=>isVideoClip(c,ui.media(c)));

  const startInspect=async()=>{
   const asset=ui.asset(s.assetId);if(!asset||asset.offline){s.err='Relink this clip first.';draw();return;}
   let settings;
   try{settings=buildInspectSettings(savedInspect);}catch(e){s.err=String(e.message||e);draw();return;}
   s.err='';await T.start(TOOLS.inspect,asset.id,{tool:TOOLS.inspect,media:mediaPayload(asset),settings});
  };
  const startBuild=async()=>{
   const asset=ui.asset(s.assetId);if(!asset||asset.offline){s.err='Relink this clip first.';draw();return;}
   let settings;
   try{settings=buildMasterSettings({...savedBuild,source_color:savedInspect.source_color,sdr_white:savedInspect.sdr_white});}catch(e){s.err=String(e.message||e);draw();return;}
   s.err='';await T.start(TOOLS.build,asset.id,{tool:TOOLS.build,media:mediaPayload(asset),settings});
  };
  const startReview=async()=>{
   const asset=ui.asset(s.assetId);if(!asset||asset.offline){s.err='Relink this clip first.';draw();return;}
   let settings;
   try{settings=buildReviewSettings({...savedReview,source_color:savedInspect.source_color,sdr_white:savedInspect.sdr_white,highlights:savedBuild.highlights,out_of_range_color:savedBuild.out_of_range_color});}catch(e){s.err=String(e.message||e);draw();return;}
   s.err='';await T.start(TOOLS.review,asset.id,{tool:TOOLS.review,media:mediaPayload(asset),settings});
  };

  const verifyManifest=async jobId=>{
   if(s.verifying[jobId])return;
   s.verifying[jobId]=true;s.err='';draw();
   try{
    const res=await T.ask('master-verify',{job_id:jobId},T.who());
    if(session!==s)return;
    s.verified[jobId]=res;
    toast(res.ok?'Manifest verified · '+(res.files||0)+' files':'Manifest check found issues');
   }catch(e){
    if(session===s)s.err=String(e.message||e);
   }finally{
    if(session===s){delete s.verifying[jobId];draw();}
   }
  };
  const saveJobFile=async(jobId,label)=>{
   s.err='';
   try{
    if((await T.ask('save',{id:jobId,index:0},T.who())).saved)toast('Saved '+label);
   }catch(e){if(session===s){s.err=String(e.message||e);draw();}}
  };
  const saveSidecar=async(jobId,kind,label)=>{
   s.err='';
   try{
    if((await T.ask('master-save-sidecar',{job_id:jobId,kind},T.who())).saved)toast('Saved '+label);
   }catch(e){if(session===s){s.err=String(e.message||e);draw();}}
  };

  function addNotes(card,notes){
   if(!Array.isArray(notes)||!notes.length)return;
   const d=ui.el('details','tool-more');d.append(ui.el('summary','','Notes ('+notes.length+')'));
   notes.slice(0,24).forEach(n=>d.append(ui.el('p','muted master-note',n)));
   card.append(d);
  }

  function updateBusy(toolId){
   if(!s.line)return;
   const p=T.progress(toolId,s.assetId);
   if(s.line.textContent!==p.line)s.line.textContent=p.line;
   s.time.textContent=p.time;s.time.hidden=!p.time;
   s.goFront.hidden=!p.front;
   s.meter.hidden=p.value==null;if(p.value!=null)s.meter.value=p.value;
  }

  const draw=()=>{
   if(!wrap.isConnected){cleanup();return;}
   if(ui.movie()!==s.movie){cleanup();ui.close();return;}
   const asset=ui.asset(s.assetId);
   const toolId=activeTool();
   const working=T.busy(toolId,s.assetId);
   const latest=T.latest(toolId,s.assetId);
   const done=doneOf(toolId,asset);
   const last=lastOf(toolId,asset);
   const startErr=T.problem(toolId,s.assetId);
   const away=!!(latest&&latest.elsewhere&&openJob(latest));
   const sig=JSON.stringify([
    s.tab,s.clipId,s.assetId,working,away,latest?.id,latest?.status,done?.id,startErr,s.err,
    savedBuild.format,savedBuild.color,savedReview.timecode,
    s.verified[done?.id]?.ok,s.verified[done?.id]?.files,!!s.verifying[done?.id],
   ]);
   if(s.drawn===sig){if(working)updateBusy(toolId);return;}
   const held=wrap.contains(document.activeElement)?document.activeElement:null;
   const key=held?.dataset.task,first=!s.drawn;
   s.drawn=sig;s.line=null;wrap.replaceChildren();

   const clips=videoClips();
   if(clips.length>1){
    const opts=clips.map(c=>[c.id,c.name||ui.media(c)?.name||'Clip']);
    wrap.append(ui.field('Clip',task(ui.choice('Clip',opts,s.clipId,v=>{
     const next=ui.clip(v),na=next&&ui.media(next);
     if(next&&na){s.clipId=next.id;s.assetId=na.id;s.err='';draw();}
    }),'master-clip')));
   }else if(asset){
    const head=ui.el('div','master-card-head');
    head.append(ui.el('strong','',asset.name||'Clip'),badge('',asset.width&&asset.height?asset.width+'×'+asset.height:'Video'));
    wrap.append(head);
   }

   const modes=ui.el('div','movie-segments master-modes');
   for(const [k,label] of [['inspect','Inspect'],['build','Master'],['review','Review']]){
    const b=task(ui.btn(label+' tab',null,()=>{s.tab=k;s.err='';draw();},label),'master-tab-'+k);
    ui.attr(b,'aria-pressed',s.tab===k);modes.append(b);
   }
   wrap.append(modes);

   if(working){
    const box=ui.el('div','tool-busy');
    s.line=ui.el('p','tool-line strong');ui.attr(s.line,'role','status');
    s.meter=ui.el('progress');s.meter.max=1;ui.attr(s.meter,'aria-label','Master progress');
    s.time=ui.el('p','tool-line');
    s.goFront=ui.btn('Show it','list',()=>{const f=T.progress(toolId,s.assetId).front;if(f)return T.reveal(f);},'Show it');
    const row=ui.row();
    if(!away)row.append(task(ui.btn('Cancel','close',()=>T.stop(toolId,s.assetId),'Cancel'),'stop'));
    row.append(s.goFront);
    box.append(s.line,s.meter,s.time,row,ui.el('p','tool-line small','You can close this and keep editing.'));
    wrap.append(box);updateBusy(toolId);
   }

   const errMsg=s.err||startErr||(!working&&last&&last.status!=='done'&&last.status!=='cancelled'?last.error:'');
   if(errMsg){
    const p=ui.el('p','tool-line strong master-err',errMsg);ui.attr(p,'role','status');wrap.append(p);
   }

   if(s.tab==='inspect'){
    const form=ui.el('div','master-card');
    form.append(ui.field('Source color',task(ui.choice('Source color',SOURCE_COLORS,savedInspect.source_color,v=>{savedInspect.source_color=v;}),'master-source-color')));
    const sdr=task(ui.el('input'),'master-sdr-white');
    sdr.type='number';sdr.min='80';sdr.max='480';sdr.value=savedInspect.sdr_white;
    sdr.oninput=()=>{savedInspect.sdr_white=sdr.value;};
    form.append(ui.field('SDR white (nits)',sdr));
    const run=task(ui.btn('Inspect color and light','scopes',startInspect,'Inspect color & light','commit'),'master-inspect-run');
    run.disabled=working;
    form.append(ui.row(run));
    wrap.append(form);

    if(done){
     const r=done.result||{};
     const card=ui.el('div','master-card');
     const cHead=ui.el('div','master-card-head');
     cHead.append(ui.el('strong','',colorLabel(r.color)),badge(r.hdr?'amber':'ok',r.hdr?'HDR':'SDR'));
     card.append(cHead);
     const lum=r.luminance||{},lt=r.light||{};
     const grid=ui.el('div','master-metrics');
     grid.append(
      metric('MaxCLL',fmtNits(lt.max_cll)),
      metric('MaxFALL',fmtNits(lt.max_fall)),
      metric('p50',fmtNits(lum.p50)),
      metric('p99.9',fmtNits(lum.p999)),
      metric('Out 709',fmtPct(r.outside_bt709_percent)),
      metric('Out P3',fmtPct(r.outside_p3_percent)),
     );
     card.append(grid);
     const bars=histogramBars(r);
     if(bars.length){
      const hist=ui.el('div','master-hist');ui.attr(hist,'role','img');ui.attr(hist,'aria-label','PQ luminance histogram from 0 to 10,000 nits');
      bars.forEach((h,i)=>{const bar=ui.el('div','master-bar');bar.style.height=Math.max(2,h)+'%';bar.title='Bin '+(i+1)+'/64';hist.append(bar);});
      card.append(hist);
     }
     addNotes(card,r.notes);
     wrap.append(card);
    }
   }else if(s.tab==='build'){
    const form=ui.el('div','master-card');
    form.append(
     ui.field('Format',task(ui.choice('Master format',FORMATS,savedBuild.format,v=>{savedBuild.format=v;draw();}),'master-format')),
     ui.field('Target color',task(ui.choice('Target color',TARGET_COLORS,savedBuild.color,v=>{savedBuild.color=v;draw();}),'master-color')),
     ui.field('Highlights',task(ui.choice('Highlights',[['roll-off','Roll-off (smooth)'],['clip','Hard clip']],savedBuild.highlights,v=>{savedBuild.highlights=v;}),'master-highlights')),
     ui.field('Out-of-range',task(ui.choice('Out-of-range',[['soft','Soft bring-in'],['clip','Clip']],savedBuild.out_of_range_color,v=>{savedBuild.out_of_range_color=v;}),'master-oor')),
    );
    const nm=task(ui.el('input'),'master-name');
    nm.placeholder='master';nm.value=savedBuild.name;nm.oninput=()=>{savedBuild.name=nm.value;};
    form.append(ui.field('Master name',nm));
    const tc=task(ui.el('input'),'master-start-tc');
    tc.placeholder='00:00:00:00 (optional)';tc.value=savedBuild.start_timecode;tc.oninput=()=>{savedBuild.start_timecode=tc.value;};
    form.append(ui.field('Start TC',tc));
    if(isLossyCodec(savedBuild.format)){
     const q=task(ui.el('input'),'master-quality');
     q.type='number';q.min='0';q.max='51';q.value=savedBuild.quality;q.oninput=()=>{savedBuild.quality=q.value;};
     form.append(ui.field('Quality (CRF)',q));
    }
    form.append(ui.field('Audio target',task(ui.choice('Audio target',AUDIO_TARGETS,savedBuild.audio_lufs,v=>{savedBuild.audio_lufs=v;}),'master-audio-lufs')));
    const run=task(ui.btn('Build master','export',startBuild,'Build master','commit'),'master-build-run');
    run.disabled=working;
    form.append(ui.row(run));
    wrap.append(form);

    if(done){
     const r=done.result||{},pic=r.picture||{},f0=(r.files||[])[0]||{},chk=r.checks||{};
     const ver=s.verified[done.id];
     const card=ui.el('div','master-card');
     const cHead=ui.el('div','master-card-head');
     cHead.append(ui.el('strong','',f0.name||'Master'),ver?badge(ver.ok?'ok':'warn',ver.ok?'Verified · '+(ver.files||0)+' files':'Check failed'):badge('',colorLabel(pic.color||f0.color)));
     card.append(cHead);
     const grid=ui.el('div','master-metrics');
     grid.append(
      metric('Format',pic.format||f0.format||'—'),
      metric('Size',ui.size(f0.bytes||0)),
      metric('Frames',pic.frames!=null?String(pic.frames):'—'),
      metric('Brightness err',chk.largest_frame_brightness_error!=null?chk.largest_frame_brightness_error+' step':'—'),
     );
     card.append(grid);
     const acts=ui.el('div','master-chips');
     const vBtn=task(ui.btn('Verify manifest','check',()=>verifyManifest(done.id),s.verifying[done.id]?'Verifying…':'Verify manifest','master-chip'),'master-verify');
     vBtn.disabled=!!s.verifying[done.id];
     acts.append(
      task(ui.btn('Save master','export',()=>saveJobFile(done.id,f0.name||'master'),'Save master','commit'),'master-save-file'),
      vBtn,
      task(ui.btn('Save manifest','export',()=>saveSidecar(done.id,'manifest','manifest.json'),'Save manifest','master-chip'),'master-save-manifest'),
      task(ui.btn('Save hashes CSV','export',()=>saveSidecar(done.id,'frames','frames.csv'),'Save hashes CSV','master-chip'),'master-save-frames'),
     );
     card.append(acts);
     addNotes(card,r.notes);
     wrap.append(card);
    }
   }else{
    const form=ui.el('div','master-card');
    const wm=task(ui.el('input'),'master-watermark');
    wm.placeholder='e.g. STUDIO PREVIEW';wm.maxLength=80;wm.value=savedReview.watermark;
    wm.oninput=()=>{savedReview.watermark=wm.value;};
    form.append(ui.field('Watermark',wm));
    const tcWrap=ui.el('label','tool-place');
    const tcBox=task(ui.el('input'),'master-review-tc');
    tcBox.type='checkbox';tcBox.checked=savedReview.timecode;
    tcBox.onchange=()=>{savedReview.timecode=tcBox.checked;draw();};
    tcWrap.append(tcBox,ui.el('span','','Burn in timecode'));
    form.append(tcWrap);
    const stc=task(ui.el('input'),'master-review-start-tc');
    stc.placeholder='00:00:00:00 (optional)';stc.value=savedReview.start_timecode;stc.oninput=()=>{savedReview.start_timecode=stc.value;};
    form.append(ui.field('Start TC',stc));
    form.append(ui.field('Height',task(ui.choice('Review height',REVIEW_HEIGHTS,savedReview.height,v=>{savedReview.height=v;}),'master-review-height')));
    const op=task(ui.el('input'),'master-review-opacity');
    op.type='number';op.min='0.05';op.max='1';op.step='0.05';op.value=savedReview.opacity;op.oninput=()=>{savedReview.opacity=op.value;};
    form.append(ui.field('Opacity',op));
    const run=task(ui.btn('Make review copy','export',startReview,'Make review copy','commit'),'master-review-run');
    run.disabled=working;
    form.append(ui.row(run));
    wrap.append(form);

    if(done){
     const r=done.result||{},f0=(r.files||[])[0]||{};
     const card=ui.el('div','master-card');
     const cHead=ui.el('div','master-card-head');
     cHead.append(ui.el('strong','',r.width+'×'+r.height+' · '+(r.frames||0)+' fr'),badge('ok',r.timecode_shown?'TC on':'SDR'));
     card.append(cHead);
     const badges=ui.el('div','master-chips');
     if(r.watermark)badges.append(badge('',String(r.watermark)));
     if(r.start_timecode)badges.append(badge('',r.start_timecode));
     if(badges.childNodes.length)card.append(badges);
     card.append(ui.row(task(ui.btn('Save review MP4','export',()=>saveJobFile(done.id,'review.mp4'),'Save review MP4','commit'),'master-review-save')));
     addNotes(card,r.notes);
     wrap.append(card);
    }
   }

   if(held)((key&&wrap.querySelector('[data-task="'+key+'"]'))||wrap.querySelector('button:not([hidden]):not(:disabled)'))?.focus({preventScroll:true});
   else if(first)wrap.parentElement.scrollTop=0;
  };

  s.draw=draw;
  ui.panel('master-assist','Master & review copy',wrap,cleanup);
  draw();
 }

 const draw=()=>{session?.draw?.();};
 const edited=()=>{session?.draw?.();};
 const reset=()=>{session=null;};
 const keys=()=>false;

 return {install,open,openHere,shows,draw,edited,reset,keys,model};
})();
if(typeof module!=='undefined'&&module.exports)module.exports=masterAssist;
