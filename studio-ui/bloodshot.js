'use strict';
// Bloodshot Studio panel: always-on CinemaGrade AgX, Easing, BS.1770-4 Loudness/Ducking,
// 12-viseme Lip-Sync, Contact Sheets/Thumbnails, Procedural Title Plates, and optional
// native Bloodshot CLI rendering & tracking (main window Tauri IPC only).
const bloodshotDesk=(()=>{
 let pollTimer=null,activeJobId=null,catalog=null,selectedDemo='celadon',params={},frame=57,statusInfo=null,mounted=false,activeTab='demos';
 const call=(action,args={})=>{
  if(!native)return Promise.reject(Error('Bloodshot Studio runs inside the desktop app.'));
  return native('studio_bloodshot',{action,args});
 };
 const pickMedia=(videoOnly=false)=>native?native('studio_choose_media',{videoOnly,imageOnly:false}):Promise.resolve(null);
 const stopPoll=()=>{if(pollTimer){clearInterval(pollTimer);pollTimer=null;}};
 const fmtBytes=b=>b>=1048576?(b/1048576).toFixed(1)+' MB':Math.max(1,Math.round(b/1024))+' KB';
 function demoSpec(){return catalog?.demos?.find(d=>d.id===selectedDemo)||null;}
 function resetParams(){
  params={};
  const d=demoSpec();if(!d)return;
  frame=d.default_frame||57;
  for(const p of d.params||[])params[p.name]=p.default;
 }
 function labeledInput(labelText,type='text',val=''){
  const wrap=node('label','bs-field');
  wrap.append(node('span','',labelText));
  const el=node(type==='textarea'?'textarea':'input');
  if(type!=='textarea')el.type=type;
  else el.rows=3;
  el.value=val;
  wrap.append(el);
  return {wrap,el};
 }
 function open(initialTab){
  if(panels.mode)return;
  if(typeof initialTab==='string')activeTab=initialTab;
  const wrap=node('div','bs-panel');

  const statusCard=node('section','bs-card');
  const statusLine=node('p','bs-line','Checking Bloodshot…');
  statusLine.setAttribute('role','status');
  const alwaysLine=node('p','bs-meta','Always-on native Rust: 6 AgX stocks, 11 curves, tracking, contact sheets, BS.1770-4 LUFS/duck, 12-viseme lip-sync, flash/signal QA.');
  statusCard.append(node('strong','','Engine status'),statusLine,alwaysLine);

  const tabsBar=node('div','bs-tabs');tabsBar.setAttribute('role','tablist');tabsBar.setAttribute('aria-label','Bloodshot Studio tools');
  const tabDefs=[['demos','Demos'],['track','Track & Sheets'],['audio','Audio'],['motion','Motion & Lip-Sync'],['library','Library']];
  const panes=new Map(),tabButtons=new Map();

  function selectTab(id){
   activeTab=id;
   for(const [k,p] of panes)p.hidden=k!==id;
   for(const [k,b] of tabButtons){b.setAttribute('aria-selected',String(k===id));b.tabIndex=k===id?0:-1;}
   if(id==='library')void loadLibrary();
  }
  for(const [id,label] of tabDefs){
   const b=button(label,label,()=>selectTab(id));
   b.setAttribute('role','tab');
   b.setAttribute('aria-selected',String(id===activeTab));
   tabsBar.append(b);tabButtons.set(id,b);
   const pane=node('div','bs-panel');pane.setAttribute('role','tabpanel');pane.hidden=id!==activeTab;
   panes.set(id,pane);
  }

  // --- Shared job/preview output ---
  const jobLine=node('p','bs-meta','');jobLine.setAttribute('role','status');
  const previewCard=node('section','bs-card');previewCard.hidden=true;
  const previewTitle=node('strong','','Preview');
  const previewImg=node('img','bs-preview');previewImg.alt='Bloodshot generated preview';
  previewCard.append(previewTitle,previewImg);
  const outPre=node('pre','bs-output');outPre.hidden=true;

  const showJson=(data)=>{outPre.textContent=typeof data==='string'?data:JSON.stringify(data,null,2);outPre.hidden=false;};
  const showPoster=async(name)=>{
   const p=await call('poster',{name});
   previewTitle.textContent=p.name;previewImg.src=p.data_url;previewCard.hidden=false;
  };

  // --- Tab 1: Demos ---
  const demoCard=node('section','bs-card');
  const demoLabel=node('label','bs-field');demoLabel.append(node('span','','Built-in film'));
  const demoSelect=node('select');demoSelect.setAttribute('aria-label','Built-in Bloodshot film');
  demoLabel.append(demoSelect);
  const frameF=labeledInput('Still frame','number',String(frame));frameF.el.min='0';frameF.el.max='600';frameF.el.step='1';
  frameF.el.onchange=()=>{frame=Math.max(0,Math.min(600,Math.round(Number(frameF.el.value)||0)));frameF.el.value=String(frame);};
  const paramBox=node('div','bs-params');
  const demoActions=node('div','bs-actions');
  const renderStillBtn=button('Render still (PNG)','Render PNG still with Bloodshot',()=>startJob('render_still'));
  renderStillBtn.className='commit';
  const renderFilmBtn=button('Render film (MP4)','Render MP4 film with Bloodshot',()=>startJob('render_film'));
  const probeBtn=button('Probe engine','Inspect Bloodshot engine capabilities',async()=>{
   jobLine.textContent='Probing native Bloodshot CLI…';
   try{const res=await call('probe');showJson(res);jobLine.textContent='Probe complete.';}
   catch(e){jobLine.textContent=String(e.message||e);}
  });
  const cancelBtn=button('Cancel','Cancel active Bloodshot render',async()=>{
   if(!activeJobId)return;
   try{await call('cancel',{id:activeJobId});jobLine.textContent='Cancelling…';}catch(e){jobLine.textContent=String(e.message||e);}
  });
  cancelBtn.hidden=true;
  demoActions.append(renderStillBtn,renderFilmBtn,probeBtn,cancelBtn);
  demoCard.append(demoLabel,frameF.wrap,paramBox,demoActions);
  panes.get('demos').append(demoCard);

  // --- Tab 2: Track & Contact Sheets ---
  const sheetCard=node('section','bs-card');
  sheetCard.append(node('strong','','Contact sheet & thumbnail picks'));
  const mediaF=labeledInput('Video file','text','');
  const pickVidBtn=button('Choose video…','Choose video file',async()=>{const p=await pickMedia(true);if(p)mediaF.el.value=p;});
  const sheetGrid=node('div','bs-grid2');
  const countF=labeledInput('Frames','number','12');countF.el.min='4';countF.el.max='36';
  const colsF=labeledInput('Columns','number','4');colsF.el.min='2';colsF.el.max='6';
  sheetGrid.append(countF.wrap,colsF.wrap);
  const sheetActions=node('div','bs-actions');
  const sheetBtn=button('Make contact sheet','Generate review contact sheet',async()=>{
   if(!mediaF.el.value.trim())return(jobLine.textContent='Choose a video file first.');
   jobLine.textContent='Generating contact sheet…';
   try{
    const res=await call('contact_sheet',{file:mediaF.el.value.trim(),count:Number(countF.el.value)||12,cols:Number(colsF.el.value)||4});
    jobLine.textContent='Sheet saved: '+res.output_name+' ('+res.engine+')';
    await showPoster(res.output_name);await loadLibrary();
   }catch(e){jobLine.textContent=String(e.message||e);}
  });
  sheetBtn.className='commit';
  const thumbBtn=button('Pick top 3 thumbnails','Score video frames for sharpness and contrast',async()=>{
   if(!mediaF.el.value.trim())return(jobLine.textContent='Choose a video file first.');
   jobLine.textContent='Scoring video frames…';
   try{
    const res=await call('pick_thumbnails',{file:mediaF.el.value.trim()});
    showJson(res);
    const first=res?.candidates?.[0];
    if(first){await showPoster(first.name);jobLine.textContent='Saved '+res.candidates.length+' thumbnail picks. Top: '+first.name;}
    else jobLine.textContent='No thumbnails could be scored.';
    await loadLibrary();
   }catch(e){jobLine.textContent=String(e.message||e);}
  });
  sheetActions.append(pickVidBtn,sheetBtn,thumbBtn);
  sheetCard.append(mediaF.wrap,sheetGrid,sheetActions);

  const trackCard=node('section','bs-card');
  trackCard.append(node('strong','','Subject tracking (9:16 vertical & callouts)'));
  const rangeGrid=node('div','bs-grid2');
  const fromF=labeledInput('From frame','number','0');fromF.el.min='0';
  const toF=labeledInput('To frame','number','90');toF.el.min='1';
  rangeGrid.append(fromF.wrap,toF.wrap);
  const roiGrid=node('div','bs-grid4');
  const rxF=labeledInput('ROI X','number','400'),ryF=labeledInput('Y','number','200'),rwF=labeledInput('W','number','320'),rhF=labeledInput('H','number','320');
  roiGrid.append(rxF.wrap,ryF.wrap,rwF.wrap,rhF.wrap);
  const trackBtn=button('Track subject','Track subject region to JSON keyframes',async()=>{
   if(!mediaF.el.value.trim())return(jobLine.textContent='Choose a video file first.');
   jobLine.textContent='Tracking subject…';
   try{
    const res=await call('track_subject',{file:mediaF.el.value.trim(),from:Number(fromF.el.value)||0,to:Number(toF.el.value)||90,roi:[Number(rxF.el.value)||0,Number(ryF.el.value)||0,Number(rwF.el.value)||320,Number(rhF.el.value)||320]});
    showJson({output_name:res.output_name,frames_tracked:res.frames_tracked,first_crop:res.vertical_crop_keys?.[0]});
    jobLine.textContent='Tracked '+res.frames_tracked+' frames -> '+res.output_name;
    await loadLibrary();
   }catch(e){jobLine.textContent=String(e.message||e);}
  });
  trackCard.append(rangeGrid,roiGrid,trackBtn);
  panes.get('track').append(sheetCard,trackCard);

  // --- Tab 3: Audio Master & Duck ---
  const audioCard=node('section','bs-card');
  audioCard.append(node('strong','','BS.1770-4 loudness & mastering'));
  const audFileF=labeledInput('Audio or video file','text','');
  const pickAudBtn=button('Choose file…','Choose audio or video file',async()=>{const p=await pickMedia(false);if(p)audFileF.el.value=p;});
  const targetSel=node('select');
  for(const [v,lbl] of [['-16','-16 LUFS (Podcast / Stereo)'],['-14','-14 LUFS (YouTube)'],['-23','-23 LUFS (Broadcast EBU R128)']]){
   const o=node('option','',lbl);o.value=v;targetSel.append(o);
  }
  const targetWrap=node('label','bs-field');targetWrap.append(node('span','','Mastering target'),targetSel);
  const audActions=node('div','bs-actions');
  const meterBtn=button('Measure LUFS','Measure BS.1770-4 loudness and true peak',async()=>{
   if(!audFileF.el.value.trim())return(jobLine.textContent='Choose an audio or video file first.');
   jobLine.textContent='Measuring loudness…';
   try{const res=await call('loudness_check',{file:audFileF.el.value.trim()});showJson(res);jobLine.textContent='Integrated: '+res.stats.integrated_lufs.toFixed(1)+' LUFS · TP: '+res.stats.true_peak_dbtp.toFixed(1)+' dBTP';}
   catch(e){jobLine.textContent=String(e.message||e);}
  });
  const masterBtn=button('Master WAV','Normalize loudness with true-peak limiter',async()=>{
   if(!audFileF.el.value.trim())return(jobLine.textContent='Choose an audio or video file first.');
   jobLine.textContent='Mastering audio…';
   try{
    const res=await call('master_audio',{file:audFileF.el.value.trim(),target_lufs:Number(targetSel.value)||-16,ceiling_dbtp:-1.0});
    showJson(res);jobLine.textContent='Mastered '+res.output_name+' ('+res.after.integrated_lufs.toFixed(1)+' LUFS)';await loadLibrary();
   }catch(e){jobLine.textContent=String(e.message||e);}
  });
  masterBtn.className='commit';
  audActions.append(pickAudBtn,meterBtn,masterBtn);
  audioCard.append(audFileF.wrap,targetWrap,audActions);

  const duckCard=node('section','bs-card');
  duckCard.append(node('strong','','Auto-duck music under voice'));
  const guideF=labeledInput('Voice guide file','text','');
  const pickGuideBtn=button('Choose voice…','Choose voice guide file',async()=>{const p=await pickMedia(false);if(p)guideF.el.value=p;});
  const depthF=labeledInput('Duck depth (dB)','number','-12');depthF.el.min='-24';depthF.el.max='-2';
  const duckBtn=button('Duck bed WAV','Generate lookahead sidechain-ducked music WAV',async()=>{
   if(!audFileF.el.value.trim()||!guideF.el.value.trim())return(jobLine.textContent='Choose both a music bed and a voice guide file.');
   jobLine.textContent='Applying lookahead ducking…';
   try{
    const res=await call('duck_bed',{bed_file:audFileF.el.value.trim(),guide_file:guideF.el.value.trim(),depth_db:Number(depthF.el.value)||-12});
    showJson(res);jobLine.textContent='Saved '+res.output_name;await loadLibrary();
   }catch(e){jobLine.textContent=String(e.message||e);}
  });
  duckCard.append(guideF.wrap,depthF.wrap,node('div','bs-actions'),duckBtn);
  duckCard.lastChild.previousSibling.append(pickGuideBtn);
  panes.get('audio').append(audioCard,duckCard);

  // --- Tab 4: Motion Plates & 12-Viseme Lip-Sync ---
  const plateCard=node('section','bs-card');
  plateCard.append(node('strong','','Procedural motion title plate (JSON)'));
  const headF=labeledInput('Headline','text','Studio Live');
  const subF=labeledInput('Subtitle','text','Episode 4');
  const styleSel=node('select');
  for(const [v,lbl] of [['lower_third','Lower third'],['title_card','Title card'],['kinetic_badge','Kinetic badge']]){
   const o=node('option','',lbl);o.value=v;styleSel.append(o);
  }
  const styleWrap=node('label','bs-field');styleWrap.append(node('span','','Style'),styleSel);
  const plateColors=node('div','bs-grid2');
  const inkF=labeledInput('Text color','color','#faf9f6'),bgF=labeledInput('Background','color','#14171c');
  plateColors.append(inkF.wrap,bgF.wrap);
  const plateBtn=button('Generate plate JSON','Write WCAG-checked procedural motion plate JSON',async()=>{
   try{
    const res=await call('project_title_plate',{headline:headF.el.value,subtitle:subF.el.value,style:styleSel.value,ink:inkF.el.value,background:bgF.el.value});
    showJson(res.plate);jobLine.textContent='Saved '+res.output_name+' · Contrast '+res.plate.wcag_contrast.ratio+':1 ('+res.plate.wcag_contrast.level+')';
    await loadLibrary();
   }catch(e){jobLine.textContent=String(e.message||e);}
  });
  plateBtn.className='commit';
  plateCard.append(headF.wrap,subF.wrap,styleWrap,plateColors,plateBtn);

  const lipCard=node('section','bs-card');
  lipCard.append(node('strong','','12-viseme lip-sync generator'));
  const scriptF=labeledInput('Dialogue line','textarea','Hello studio, welcome to Bloodshot!');
  const lipGrid=node('div','bs-grid2');
  const fpsF=labeledInput('FPS','number','24');fpsF.el.min='12';fpsF.el.max='30';
  const secF=labeledInput('Seconds','number','4');secF.el.min='1';secF.el.max='15';
  lipGrid.append(fpsF.wrap,secF.wrap);
  const lipBtn=button('Build lip-sync keyframes','Generate Aardman / Preston-Blair visemes & blinks',async()=>{
   try{
    const res=await call('lipsync',{script:scriptF.el.value,fps:Number(fpsF.el.value)||24,seconds:Number(secF.el.value)||4});
    showJson({word_count:res.word_count,viseme_keys:res.visemes.length,blinks:res.blinks.length,face:res.face.slice(0,24)});
    jobLine.textContent='Generated '+res.face.length+' animation face keyframes and '+res.blinks.length+' blink transitions.';
   }catch(e){jobLine.textContent=String(e.message||e);}
  });
  lipCard.append(scriptF.wrap,lipGrid,lipBtn);
  panes.get('motion').append(plateCard,lipCard);

  // --- Tab 5: Library ---
  const libCard=node('section','bs-card');
  const libHead=node('div','bs-row');
  libHead.append(node('strong','','Rendered library'),button('Refresh','Refresh Bloodshot renders',loadLibrary));
  const libList=node('ul','bs-lib');
  libCard.append(libHead,libList);
  panes.get('library').append(libCard);

  const creditCard=node('section','bs-card');
  creditCard.append(
   node('strong','','Credits'),
   node('p','bs-meta','Built on Bloodshot & Blood by Kit Langton, Luke Parker, Dax Raad, and Anomaly contributors (anomalyco/bloodshot, MIT). AgX by Troy James Sobotka and Eary Chow.')
  );

  wrap.append(statusCard,tabsBar,...panes.values(),jobLine,previewCard,outPre,creditCard);

  const setBusy=(busy)=>{
   renderStillBtn.disabled=busy||!statusInfo?.available;
   renderFilmBtn.disabled=busy||!statusInfo?.available;
   probeBtn.disabled=busy||!statusInfo?.available;
   trackBtn.disabled=busy;
   cancelBtn.hidden=!busy;
  };
  function drawParams(){
   paramBox.replaceChildren();
   const d=demoSpec();if(!d)return;
   frameF.el.max=String(d.max_frame||600);
   frameF.el.value=String(frame);
   if(!(d.params||[]).length){
    paramBox.append(node('p','bs-meta',d.description||'Fixed procedural study.'));
    return;
   }
   paramBox.append(node('p','bs-meta',d.description||''));
   for(const p of d.params){
    const row=node('label','bs-field');
    const head=node('span','bs-param-head');
    const out=node('output','mono',String(params[p.name]??p.default));
    head.append(node('span','',p.label),out);
    const range=node('input');range.type='range';
    range.min=String(p.min);range.max=String(p.max);range.step=String(p.step);
    range.value=String(params[p.name]??p.default);
    range.setAttribute('aria-label',p.label);
    range.oninput=()=>{const v=Number(range.value);params[p.name]=v;out.textContent=String(v);};
    row.append(head,range);paramBox.append(row);
   }
  }
  async function loadLibrary(){
   try{
    const res=await call('library');
    const items=res?.items||[];
    libList.replaceChildren();
    if(!items.length){libList.append(node('li','bs-meta','No renders yet.'));return;}
    for(const item of items){
     const li=node('li','bs-lib-item');
     const info=node('div','bs-lib-info');
     info.append(node('span','bs-lib-name',item.name),node('small','bs-meta',item.kind+' · '+fmtBytes(item.bytes)));
     li.append(info);
     if(item.kind==='still'){
      li.append(button('Preview','Preview '+item.name,async()=>{
       try{await showPoster(item.name);}catch(e){jobLine.textContent=String(e.message||e);}
      }));
     }
     libList.append(li);
    }
   }catch(e){jobLine.textContent=String(e.message||e);}
  }
  async function startJob(kind){
   try{
    const res=await call(kind,{demo:selectedDemo,frame,params});
    activeJobId=res.id;setBusy(true);
    jobLine.textContent='Rendering '+res.output_name+'…';
    stopPoll();
    pollTimer=setInterval(async()=>{
     if(!activeJobId)return stopPoll();
     try{
      const js=await call('job_status',{id:activeJobId});
      if(js.status==='running'){jobLine.textContent='Rendering '+js.output_name+'…';return;}
      stopPoll();activeJobId=null;setBusy(false);
      if(js.status==='done'){
       jobLine.textContent='Finished '+js.output_name;
       await loadLibrary();
       if(js.kind==='render_still')await showPoster(js.output_name);
      }else if(js.status==='cancelled'){jobLine.textContent='Cancelled.';}
      else{jobLine.textContent=(js.error||'Render failed.')+(js.log_tail?' '+js.log_tail.slice(0,160):'');}
     }catch(e){stopPoll();activeJobId=null;setBusy(false);jobLine.textContent=String(e.message||e);}
    },450);
   }catch(e){jobLine.textContent=String(e.message||e);}
  }
  demoSelect.onchange=()=>{selectedDemo=demoSelect.value;resetParams();drawParams();};

  panels.utility('bloodshot','Bloodshot Studio',wrap,{},()=>{stopPoll();mounted=false;});
  mounted=true;
  Promise.all([call('status'),call('catalog')]).then(([st,cat])=>{
   if(!mounted)return;
   statusInfo=st;catalog=cat;
   statusLine.textContent=st.available
    ?('Optional 3D CLI ready'+(st.version?' · '+st.version:''))
    :('Native studio tools ready. Optional 3D demo CLI: '+st.setup_command);
   const a=st.always_on||{};
   alwaysLine.textContent='Always-on native Rust: '+(a.cinema_stocks||6)+' AgX stocks, '+(a.easing_curves||11)+' curves, tracking, contact sheets, BS.1770-4 LUFS/duck, 12-viseme lip-sync, flash/signal QA.';
   demoSelect.replaceChildren();
   for(const d of cat.demos||[]){const opt=node('option','',d.label);opt.value=d.id;demoSelect.append(opt);}
   demoSelect.value=selectedDemo;
   if(!Object.keys(params).length)resetParams();
   drawParams();setBusy(!!activeJobId);selectTab(activeTab);void loadLibrary();
  }).catch(e=>{statusLine.textContent=String(e.message||e);setBusy(false);});
 }
 function install(){}
 return {install,open};
})();
