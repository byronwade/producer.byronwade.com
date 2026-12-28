'use strict';
// Pre-flight exact-frame + media check and edit-vs-script/brief audit via media-check.
// Zero innerHTML. Renders inline base64 PNG proofs/evidence; never sends raw paths.
const checkAssist=(()=>{
 const PROFILES=[
  ['web','MP4 · H.264 (web)'],
  ['hevc','MP4 · HEVC 10-bit'],
  ['prores','ProRes 422 HQ'],
  ['dnx','DNxHR HQX'],
  ['lossless','FFV1 · Lossless'],
  ['gif','GIF · Animated'],
  ['png','PNG · One frame'],
  ['wav','WAV · Audio only'],
 ];
 const STORY_CHECKS=[
  ['repeated_shots','Repeated shots'],
  ['continuity','Continuity'],
  ['titles','Titles & spelling'],
  ['missing_lines','Missing lines'],
  ['missing_shots','Missing shots'],
  ['scene_order','Scene order'],
 ];
 const CHECK_LABEL=Object.fromEntries(STORY_CHECKS);

 const clock=s=>{const n=Math.max(0,Number(s)||0),m=Math.floor(n/60);return m+':'+(n%60).toFixed(1).padStart(4,'0');};

 function hasForbiddenKey(node){
  if(!node||typeof node!=='object')return false;
  if(Array.isArray(node))return node.some(hasForbiddenKey);
  if(Object.prototype.hasOwnProperty.call(node,'files')||Object.prototype.hasOwnProperty.call(node,'reference'))return true;
  return Object.values(node).some(hasForbiddenKey);
 }

 function parseBriefInput(raw){
  const text=String(raw||'').trim();
  if(!text)return null;
  if(text.startsWith('{')){
   let parsed;
   try{parsed=JSON.parse(text);}
   catch(_){throw Error('Brief JSON could not be read. Check brackets and quotes.');}
   if(!parsed||typeof parsed!=='object'||Array.isArray(parsed)){
    throw Error('Brief JSON must be an object.');
   }
   if(hasForbiddenKey(parsed)){
    throw Error('Brief JSON cannot reference local file paths (files or reference).');
   }
   return parsed;
  }
  const scenes=[],lines=[],titles=[],shots=[],names=[];
  let shotNum=0;
  for(const rawLine of text.split(/\r?\n/)){
   const line=rawLine.trim();
   if(!line)continue;
   const upper=line.toUpperCase();
   const split=line.indexOf(':');
   if(split>0){
    const lead=upper.slice(0,split).trim();
    const rest=line.slice(split+1).trim();
    if(!rest)continue;
    if(['TITLE','SUPER','CARD','CHYRON','LOWER THIRD'].includes(lead)){titles.push(rest);continue;}
    if(lead==='SHOT'){shotNum++;shots.push({number:String(shotNum),description:rest,required:true});continue;}
    if(lead==='NAME'){names.push(rest);continue;}
    if(lead==='SCENE'){scenes.push({number:String(scenes.length+1),heading:rest});continue;}
   }
   lines.push(line);
  }
  const out={};
  if(scenes.length)out.scenes=scenes;
  if(lines.length)out.lines=lines;
  if(titles.length)out.titles=titles;
  if(shots.length)out.shots=shots;
  if(names.length)out.names_to_spell=names;
  return Object.keys(out).length?out:null;
 }

 function sanitizeMovieForCheck(data){
  if(!data||typeof data!=='object')throw Error('Open a movie first.');
  const copy=JSON.parse(JSON.stringify(data));
  if(Array.isArray(copy.assets)){
   copy.assets=copy.assets.map(a=>{
    if(!a||typeof a!=='object')return a;
    const {path:_ignoredPath,...rest}=a;
    return rest;
   });
  }
  return copy;
 }

 function buildFrameRequest(data,opts={}){
  const movie=sanitizeMovieForCheck(data);
  const playhead=Math.max(0,Math.round(Number(opts.playhead??0)));
  const profile=PROFILES.some(([k])=>k===opts.profile)?opts.profile:'web';
  const req={
   movie,
   playhead,
   profile,
   options:opts.options&&typeof opts.options==='object'?opts.options:{},
   search_frames:Math.max(0,Math.min(12,Math.round(Number(opts.searchFrames??3)))),
   read_seconds:Math.max(0,Math.min(600,Number(opts.readSeconds??60))),
  };
  if(typeof opts.previewPng==='string'&&opts.previewPng.startsWith('data:image/png;base64,')){
   req.preview_png=opts.previewPng;
  }
  return req;
 }

 function buildStoryRequest(data,opts={}){
  const movie=sanitizeMovieForCheck(data);
  const allowed=new Set(STORY_CHECKS.map(([k])=>k));
  const checks=Array.isArray(opts.checks)?opts.checks.filter(k=>allowed.has(k)):[...allowed];
  if(!checks.length)throw Error('Select at least one check to run.');
  const req={movie,checks};
  const brief=typeof opts.brief==='string'?parseBriefInput(opts.brief):opts.script||null;
  if(brief)req.script=brief;
  if(Array.isArray(opts.allowRepeats)&&opts.allowRepeats.length){
   req.allow_repeats=opts.allowRepeats.map(String);
  }
  return req;
 }

 const model={
  PROFILES,
  STORY_CHECKS,
  parseBriefInput,
  sanitizeMovieForCheck,
  buildFrameRequest,
  buildStoryRequest,
 };

 let T=null,ui=null,session=null;
 const task=(b,key)=>{b.dataset.task=key;return b;};

 function install(shared,bridge){T=shared;ui=bridge;}

 function statusBadge(kind,label){
  return ui.el('span','check-badge '+(kind||''),label);
 }

 function verdictClass(result){
  if(result==='same'||result==='ok'||result==='nothing found')return 'ok';
  if(result==='different'||result==='missing'||result==='unreadable'||result==='high')return 'warn';
  if(result==='changed'||result==='look at these'||result==='medium')return 'amber';
  return '';
 }

 function open(initialTab='frame'){
  if(!T||!ui)return;
  T.alone();
  const wrap=ui.body();wrap.classList.add('tool-sheet','check-sheet');
  const s={
   wrap,
   tab:initialTab==='story'?'story':'frame',
   profile:'web',
   withPreview:false,
   checks:new Set(['repeated_shots','continuity','titles','missing_lines','missing_shots','scene_order']),
   brief:'',
   frameView:'frame',
   busy:false,
   busyLabel:'',
   err:'',
   frameRes:null,
   storyRes:null,
   drawn:'',
  };
  session=s;
  const cleanup=()=>{if(session===s)session=null;};

  const stopActive=async()=>{
   try{await T.ask('check-stop',{},T.who());}catch(_){}
  };

  const runFrame=async()=>{
   const data=ui.data();
   let previewPng=null;
   if(s.withPreview){
    previewPng=ui.capturePreview?.()||null;
    if(!previewPng){
     s.err='Could not capture the live preview frame right now. Wait for playback to settle, render a preview, or uncheck Compare live preview.';
     draw();return;
    }
   }
   let req;
   try{
    req=buildFrameRequest(data,{
     playhead:ui.now(),
     profile:s.profile,
     previewPng,
    });
   }catch(e){s.err=String(e.message||e);draw();return;}
   s.busy=true;s.busyLabel='Checking frame and media…';s.err='';draw();
   try{
    const res=await T.ask('check-frame',req,T.who());
    if(session!==s)return;
    s.frameRes=res;
    s.frameView='frame';
    toast(res.ready_to_export?'Frame check ready to export':'Frame check found items to fix');
   }catch(e){
    if(session===s)s.err=String(e.message||e);
   }finally{
    if(session===s){s.busy=false;s.busyLabel='';draw();}
   }
  };

  const runStory=async()=>{
   const data=ui.data();
   let req;
   try{
    req=buildStoryRequest(data,{
     checks:[...s.checks],
     brief:s.brief,
    });
   }catch(e){s.err=String(e.message||e);draw();return;}
   s.busy=true;s.busyLabel='Checking edit against brief…';s.err='';draw();
   try{
    const res=await T.ask('check-story',req,T.who());
    if(session!==s)return;
    s.storyRes=res;
    const n=res.flags?.length||0;
    toast(n?n+' item'+(n===1?'':'s')+' to look at':'Nothing flagged in this check');
   }catch(e){
    if(session===s)s.err=String(e.message||e);
   }finally{
    if(session===s){s.busy=false;s.busyLabel='';draw();}
   }
  };

  const draw=()=>{
   if(!wrap.isConnected){cleanup();return;}
   const fps=ui.fps()||30;
   const playhead=ui.now()||0;
   const canPreview=!!ui.canCapturePreview?.();
   const sig=JSON.stringify([
    s.tab,s.profile,s.withPreview,canPreview,[...s.checks],s.frameView,s.busy,s.busyLabel,s.err,
    playhead,s.frameRes?.ready_to_export,s.frameRes?.frame?.number,s.frameRes?.media?.length,
    s.storyRes?.flags?.length,s.storyRes?.summary,
   ]);
   if(s.drawn===sig)return;
   const held=wrap.contains(document.activeElement)?document.activeElement:null;
   const key=held?.dataset.task,first=!s.drawn;
   s.drawn=sig;wrap.replaceChildren();

   const modes=ui.el('div','movie-segments check-modes');
   const fBtn=task(ui.btn('Frame check tab',null,()=>{s.tab='frame';s.err='';draw();},'Frame check'),'check-tab-frame');
   const sBtn=task(ui.btn('Story check tab',null,()=>{s.tab='story';s.err='';draw();},'Story check'),'check-tab-story');
   ui.attr(fBtn,'aria-pressed',s.tab==='frame');
   ui.attr(sBtn,'aria-pressed',s.tab==='story');
   modes.append(fBtn,sBtn);
   wrap.append(modes);

   if(s.busy){
    const busyBox=ui.el('div','check-busy');
    const lbl=ui.el('span','',s.busyLabel||'Checking…');ui.attr(lbl,'role','status');
    busyBox.append(lbl,task(ui.btn('Cancel check','close',stopActive,'Cancel','check-chip'),'check-stop'));
    wrap.append(busyBox);
   }

   if(s.err){
    const p=ui.el('p','tool-line strong check-err',s.err);ui.attr(p,'role','status');
    wrap.append(p);
   }

   if(s.tab==='frame'){
    const form=ui.el('div','check-card');
    const head=ui.el('div','check-card-head');
    head.append(ui.el('strong','','Exact frame check'),statusBadge('','F'+playhead+' · '+clock(playhead/fps)));
    form.append(head);
    form.append(ui.field('Format',task(ui.choice('Export format',PROFILES,s.profile,v=>{s.profile=v;draw();}),'check-profile')));
    const pvLbl=ui.el('label','tool-place'),pvCb=task(ui.el('input'),'check-with-preview');
    pvCb.type='checkbox';pvCb.disabled=!canPreview&&!s.withPreview;pvCb.checked=s.withPreview;
    pvCb.onchange=()=>{s.withPreview=pvCb.checked;draw();};
    pvLbl.append(pvCb,ui.el('span','','Compare live preview'));
    form.append(pvLbl);
    if(!canPreview){
     form.append(ui.el('p','muted check-note','Preview compare needs a composited frame without titles, captions, or keying.'));
    }
    const go=task(ui.btn('Check frame and media','check',runFrame,s.busy?'Checking…':'Check frame & media','commit'),'check-frame-run');
    go.disabled=s.busy;
    form.append(ui.row(go));
    wrap.append(form);

    if(s.frameRes){
     const r=s.frameRes;
     const card=ui.el('div','check-card');
     const rHead=ui.el('div','check-card-head');
     rHead.append(
      ui.el('strong','',r.ready_to_export?'Ready to export':'Do not export yet'),
      statusBadge(r.ready_to_export?'ok':'warn',Math.round((Number(r.media_read)||0)*100)+'% read'),
     );
     card.append(rHead);
     if(r.summary)card.append(ui.el('p','muted small check-summary',r.summary));

     const views=[];
     if(r.frame?.picture_data)views.push(['frame','Export frame',r.frame.picture_data]);
     if(r.preview?.picture_data)views.push(['preview','Preview diff',r.preview.picture_data]);
     if(r.source?.picture_data)views.push(['source','Source diff',r.source.picture_data]);
     if(views.length){
      if(views.length>1){
       const vRow=ui.el('div','check-chips');
       views.forEach(([k,lbl])=>{
        vRow.append(ui.btn(lbl,null,()=>{s.frameView=k;draw();},lbl,'check-chip'+(s.frameView===k?' active':'')));
       });
       card.append(vRow);
      }
      const activeView=views.find(([k])=>k===s.frameView)||views[0];
      const img=ui.el('img','check-frame-img');
      img.src=activeView[2];
      img.alt=activeView[1];
      card.append(img);
     }

     const vList=ui.el('div','check-metrics');
     for(const [label,sec] of [['Preview',r.preview],['Source',r.source]]){
      if(!sec)continue;
      const row=ui.el('div','check-metric');
      row.append(ui.el('small','',label),statusBadge(verdictClass(sec.result),sec.result||'not checked'));
      vList.append(row);
     }
     card.append(vList);

     if(r.covers)card.append(ui.el('p','muted check-note',r.covers));
     wrap.append(card);

     if(r.media?.length){
      const mc=ui.el('div','check-card');
      mc.append(ui.el('strong','','Media audit ('+r.media.length+')'));
      const mList=ui.el('div','check-media-list');
      r.media.slice(0,40).forEach(m=>{
       const row=ui.el('div','check-media-row');
       const title=ui.el('span','check-media-name',m.name||m.id||'Media');
       row.append(title,statusBadge(verdictClass(m.status),m.status||'unknown'));
       mList.append(row);
      });
      mc.append(mList);
      wrap.append(mc);
     }
    }
   }else{
    const form=ui.el('div','check-card');
    form.append(ui.el('strong','','Edit vs script or brief'));
    const cChips=ui.el('div','check-chips');
    STORY_CHECKS.forEach(([k,label])=>{
     const on=s.checks.has(k);
     const btn=task(ui.btn('Toggle '+label,null,()=>{
      if(s.checks.has(k)){if(s.checks.size>1)s.checks.delete(k);}else s.checks.add(k);
      draw();
     },label,'check-chip'+(on?' active':'')),'check-opt-'+k);
     ui.attr(btn,'aria-pressed',on);
     cChips.append(btn);
    });
    form.append(cChips);
    const bTa=task(ui.el('textarea'),'check-brief-input');
    bTa.rows=4;
    bTa.placeholder='Optional brief:\nTITLE: Paris, 1943\nSHOT: Wide street\nNAME: Paris\nor paste script JSON';
    bTa.value=s.brief;
    bTa.oninput=()=>{s.brief=bTa.value;};
    form.append(bTa);
    const go=task(ui.btn('Check edit against brief','search',runStory,s.busy?'Checking…':'Check edit','commit'),'check-story-run');
    go.disabled=s.busy;
    form.append(ui.row(go));
    wrap.append(form);

    if(s.storyRes){
     const r=s.storyRes;
     const sum=ui.el('div','check-card');
     const sHead=ui.el('div','check-card-head');
     const nFlags=r.flags?.length||0;
     sHead.append(ui.el('strong','',nFlags?nFlags+' flagged':'Nothing flagged'),statusBadge(nFlags?'amber':'ok',nFlags?'Review':'Clear'));
     sum.append(sHead);
     const dm=ui.el('div','check-metrics');
     for(const [k,v] of [['Sure',r.sure?.high||0],['Likely',r.sure?.medium||0],['Uncertain',r.sure?.low||0],['Shots',r.edit?.shots||0]]){
      const row=ui.el('div','check-metric');
      row.append(ui.el('small','',k),ui.el('strong','',String(v)));
      dm.append(row);
     }
     sum.append(dm);
     if(r.summary)sum.append(ui.el('p','muted small check-summary',r.summary));
     wrap.append(sum);

     (r.flags||[]).slice(0,24).forEach((f,idx)=>{
      const card=ui.el('div','check-card check-flag');
      const fHead=ui.el('div','check-card-head');
      const sureLbl=f.sure==='high'?'Sure':f.sure==='medium'?'Likely':'Uncertain';
      fHead.append(ui.el('strong','',CHECK_LABEL[f.check]||f.check||'Note'),statusBadge(verdictClass(f.sure),sureLbl));
      card.append(fHead);
      if(f.message)card.append(ui.el('p','small check-summary',f.message));
      const ev=(f.evidence||[])[0];
      if(ev?.picture_data){
       const img=ui.el('img','check-evidence-img');
       img.src=ev.picture_data;
       img.alt=ev.shows||f.message||'Evidence frame';
       card.append(img);
      }
      if(ev&&Number.isFinite(Number(ev.frame))){
       card.append(ui.row(task(ui.btn('Jump to finding '+(idx+1),'play',()=>{
        ui.showAt(Math.max(0,Math.round(Number(ev.frame))),true);
       },'Jump '+(ev.clock||clock(ev.time)),'check-chip'),'check-jump-'+idx)));
      }
      if(f.because){
       const more=ui.el('details','tool-more');more.append(ui.el('summary','','Why'));
       more.append(ui.el('p','muted small check-summary',f.because));
       card.append(more);
      }
      wrap.append(card);
     });
    }
   }

   if(held)((key&&wrap.querySelector('[data-task="'+key+'"]'))||wrap.querySelector('button:not([hidden]):not(:disabled)'))?.focus({preventScroll:true});
   else if(first)wrap.parentElement.scrollTop=0;
  };

  s.draw=draw;
  ui.panel('check-assist','Pre-flight check',wrap,cleanup);
  draw();
 }

 const draw=()=>{session?.draw?.();};
 const edited=()=>{session?.draw?.();};
 const reset=()=>{session=null;};
 const keys=()=>false;

 return {install,open,draw,edited,reset,keys,model};
})();
if(typeof module!=='undefined'&&module.exports)module.exports=checkAssist;
