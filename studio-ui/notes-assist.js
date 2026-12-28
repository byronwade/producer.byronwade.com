'use strict';
// Review notes via media-notes: plain deterministic rules, never a language model.
// Zero innerHTML. Nothing changes until a person explicitly approves an individual note ID
// with its `check` block (time, what it does, warnings, related notes) in view.
const notesAssist=(()=>{
 const FORMATS=[
  ['auto','Auto-detect'],
  ['text','Plain text'],
  ['csv','CSV / TSV table'],
  ['captions','SRT / WebVTT'],
  ['markers','EDL markers'],
 ];
 const STATUS_LABEL={
  ready:'Ready',
  approved:'Approved',
  question:'Question',
  withdrawn:'Withdrawn',
  nothing_to_do:'No change',
  waiting:'Waiting',
 };
 const rateNum=v=>{const [a,b]=String(v||'30').split('/');return Number(a)/Number(b||1);};
 const clock=s=>{const n=Math.max(0,Number(s)||0),m=Math.floor(n/60);return m+':'+(n%60).toFixed(1).padStart(4,'0');};

 function sanitizeMovieForNotes(data){
  if(!data||typeof data!=='object')throw Error('Open a movie first.');
  const copy=JSON.parse(JSON.stringify(data));
  if(Array.isArray(copy.assets)){
   copy.assets=copy.assets.map(a=>{
    if(!a||typeof a!=='object')return a;
    const {path:_p,grant:_g,...rest}=a;
    return rest;
   });
  }
  return copy;
 }

 function extractMovieWords(data){
  if(!data||!Array.isArray(data.clips))return [];
  const fps=rateNum(data.rate)||30;
  const words=[];
  const caps=data.clips
   .filter(c=>c.kind==='caption'&&String(c.text||'').trim())
   .sort((a,b)=>(a.at||0)-(b.at||0));
  for(const c of caps){
   const start=Math.max(0,(Number(c.at)||0)/fps);
   const end=Math.max(start+0.05,((Number(c.at)||0)+(Number(c.n)||1))/fps);
   const toks=String(c.text).trim().split(/\s+/).filter(Boolean);
   if(!toks.length)continue;
   const step=(end-start)/toks.length;
   toks.forEach((tok,i)=>{
    words.push({
     text:tok,
     start:Math.round((start+i*step)*1000)/1000,
     end:Math.round((start+(i+1)*step)*1000)/1000,
    });
   });
  }
  return words;
 }

 function buildReviewRequest(data,opts={}){
  const notes=String(opts.notes||'');
  if(!notes.trim())throw Error('Paste or load review notes first.');
  const format=FORMATS.some(([k])=>k===opts.format)?opts.format:'auto';
  const req={movie:sanitizeMovieForNotes(data),notes,format};
  const tc=String(opts.startTimecode||'').trim();
  if(tc)req.start_timecode=tc;
  if(opts.answers&&typeof opts.answers==='object'&&Object.keys(opts.answers).length){
   req.answers={...opts.answers};
  }
  if(opts.writtenFor)req.written_for=sanitizeMovieForNotes(opts.writtenFor);
  const words=Array.isArray(opts.words)?opts.words:extractMovieWords(data);
  if(words.length)req.words=words;
  return req;
 }

 function buildApplyRequest(sessionId,opts={}){
  if(!sessionId||typeof sessionId!=='string')throw Error('Read notes first.');
  const req={session_id:sessionId};
  if(opts.approve!==undefined){
   if(typeof opts.approve==='string'){
    if(opts.approve.trim().toLowerCase()==='all')throw Error('Approve one note at a time by its own ID.');
    throw Error('Approval list must name explicit note IDs.');
   }
   if(!Array.isArray(opts.approve))throw Error('Approval list must name explicit note IDs.');
   const clean=opts.approve.map(id=>String(id??'').trim()).filter(Boolean);
   if(clean.some(id=>id.toLowerCase()==='all'))throw Error('Approve one note at a time by its own ID.');
   if(clean.length)req.approve=clean;
  }
  if(opts.undo!==undefined){
   if(opts.undo==='all')req.undo='all';
   else if(Array.isArray(opts.undo)){
    const clean=opts.undo.map(id=>String(id??'').trim()).filter(Boolean);
    if(clean.length)req.undo=clean;
   }else{
    throw Error('Undo must be "all" or a list of note IDs.');
   }
  }
  if(opts.adjust&&typeof opts.adjust==='object'&&Object.keys(opts.adjust).length){
   req.adjust=opts.adjust;
  }
  if(opts.currentMovie)req.current_movie=sanitizeMovieForNotes(opts.currentMovie);
  return req;
 }

 // Merge applied tracks/clips/markers back onto the current movie while keeping local assets verbatim.
 function mergeAppliedMovie(currentMovie,editedMovie){
  if(!currentMovie||!editedMovie)throw Error('Missing movie to update.');
  const out=JSON.parse(JSON.stringify(currentMovie));
  const edited=JSON.parse(JSON.stringify(editedMovie));
  out.tracks=edited.tracks;
  out.clips=edited.clips;
  out.markers=Array.isArray(edited.markers)?edited.markers:[];
  if(edited.angles!==undefined)out.angles=edited.angles;
  if(edited.nests!==undefined)out.nests=edited.nests;
  return out;
 }

 const model={
  FORMATS,
  sanitizeMovieForNotes,
  extractMovieWords,
  buildReviewRequest,
  buildApplyRequest,
  mergeAppliedMovie,
 };

 let T=null,ui=null,session=null;
 const task=(b,key)=>{b.dataset.task=key;return b;};
 function install(shared,bridge){T=shared;ui=bridge;}
 function badge(kind,text){return ui.el('span','notes-badge '+(kind||''),text);}
 function badgeKind(status){
  if(status==='approved')return 'ok';
  if(status==='ready')return '';
  if(status==='question'||status==='waiting')return 'amber';
  if(status==='conflict')return 'warn';
  return '';
 }

 function open(initialTab='notes'){
  if(!T||!ui)return;
  T.alone();
  const wrap=ui.body();wrap.classList.add('tool-sheet','notes-sheet');
  const s={
   wrap,
   tab:initialTab==='report'?'report':'notes',
   format:'auto',
   startTimecode:'',
   notesText:'',
   answers:{},
   draftAnswers:{},
   review:null,
   appliedRes:null,
   appliedIds:new Set(),
   sessionId:null,
   baseMovieSnapshot:null,
   writtenFor:null,
   busy:false,
   busyLabel:'',
   err:'',
   drawn:'',
  };
  session=s;
  const cleanup=()=>{if(session===s)session=null;};

  const stopActive=async()=>{try{await T.ask('notes-stop',{},T.who());}catch(_){}};

  const noteTextByNum=num=>{
   const row=(s.review?.notes||[]).find(n=>Number(n.note)===Number(num));
   return row?{text:row.text||'',author:row.author||''}:{text:'',author:''};
  };

  const runReview=async(opts={})=>{
   const data=ui.data();
   let req;
   try{
    req=buildReviewRequest(data,{
     notes:s.notesText,
     format:s.format,
     startTimecode:s.startTimecode,
     answers:s.answers,
     writtenFor:opts.writtenFor||null,
    });
   }catch(e){s.err=String(e.message||e);draw();return;}
   s.busy=true;s.busyLabel='Reading notes…';s.err='';draw();
   try{
    const res=await T.ask('notes-review',req,T.who());
    if(session!==s)return;
    s.review=res;
    s.sessionId=res.session_id||null;
    s.baseMovieSnapshot=sanitizeMovieForNotes(data);
    s.appliedRes=null;
    s.appliedIds=new Set();
    s.writtenFor=null;
    const readyN=res.counts?.ready||0;
    toast(readyN+' proposal'+(readyN===1?'':'s')+' ready — nothing changed yet');
   }catch(e){
    if(session===s)s.err=String(e.message||e);
   }finally{
    if(session===s){s.busy=false;s.busyLabel='';draw();}
   }
  };

  const runApply=async(label,opts={})=>{
   if(!s.sessionId){s.err='Read notes first.';draw();return;}
   let req;
   try{
    const applyOpts={...opts};
    if(s.appliedRes)applyOpts.currentMovie=ui.data();
    req=buildApplyRequest(s.sessionId,applyOpts);
   }catch(e){s.err=String(e.message||e);draw();return;}
   s.busy=true;s.busyLabel=label+'…';s.err='';draw();
   try{
    const res=await T.ask('notes-apply',req,T.who());
    if(session!==s)return;
    const merged=mergeAppliedMovie(ui.data(),res.edited_movie);
    ui.applyNotesMovie(label,merged);
    s.appliedRes=res;
    s.appliedIds=new Set(Array.isArray(res.applied)?res.applied.map(String):[]);
    toast(label);
   }catch(e){
    if(session===s)s.err=String(e.message||e);
   }finally{
    if(session===s){s.busy=false;s.busyLabel='';draw();}
   }
  };

  const saveReport=async kind=>{
   if(!s.sessionId||!s.appliedRes?.has_report){s.err='Apply at least one note first.';draw();return;}
   s.err='';
   try{
    await T.ask('notes-report-save',{session_id:s.sessionId,kind},T.who());
    toast('Saved change report ('+kind.toUpperCase()+')');
   }catch(e){
    if(session===s){s.err=String(e.message||e);draw();}
   }
  };

  const loadFile=file=>{
   if(!file)return;
   if(file.size>2*1024*1024){s.err='Notes file must be under 2 MB.';draw();return;}
   const reader=new FileReader();
   reader.onload=()=>{
    s.notesText=String(reader.result||'');
    s.err='';
    draw();
   };
   reader.onerror=()=>{s.err='Could not read that notes file.';draw();};
   reader.readAsText(file);
  };

  const draw=()=>{
   if(!wrap.isConnected){cleanup();return;}
   const sig=JSON.stringify([
    s.tab,s.format,s.startTimecode,s.busy,s.busyLabel,s.err,
    s.notesText.length,s.sessionId,[...s.appliedIds],
    s.review?.counts,s.appliedRes?.length_after,s.appliedRes?.changes?.length,
   ]);
   if(s.drawn===sig)return;
   const held=wrap.contains(document.activeElement)?document.activeElement:null;
   const key=held?.dataset.task,first=!s.drawn;
   s.drawn=sig;wrap.replaceChildren();

   const disclosure=ui.el('p','notes-method',s.review?.method||'Plain rules, not a language model. Nothing changes until you approve it.');
   wrap.append(disclosure);

   const modes=ui.el('div','movie-segments notes-modes');
   const nBtn=task(ui.btn('Notes tab',null,()=>{s.tab='notes';s.err='';draw();},'Notes'),'notes-tab-notes');
   const rBtn=task(ui.btn('Report tab',null,()=>{s.tab='report';s.err='';draw();},'Report'),'notes-tab-report');
   ui.attr(nBtn,'aria-pressed',s.tab==='notes');
   ui.attr(rBtn,'aria-pressed',s.tab==='report');
   modes.append(nBtn,rBtn);
   wrap.append(modes);

   if(s.busy){
    const busyBox=ui.el('div','notes-busy');
    const lbl=ui.el('span','',s.busyLabel||'Working…');ui.attr(lbl,'role','status');
    busyBox.append(lbl,task(ui.btn('Cancel notes','close',stopActive,'Cancel','notes-chip'),'notes-stop'));
    wrap.append(busyBox);
   }
   if(s.err){
    const p=ui.el('p','tool-line strong notes-err',s.err);ui.attr(p,'role','status');
    wrap.append(p);
   }

   if(s.tab==='notes'){
    const form=ui.el('div','notes-card');
    form.append(ui.field('Format',task(ui.choice('Notes format',FORMATS,s.format,v=>{s.format=v;draw();}),'notes-format')));
    const tc=task(ui.el('input'),'notes-start-tc');
    tc.placeholder='00:00:00:00 (optional)';tc.value=s.startTimecode;
    tc.oninput=()=>{s.startTimecode=tc.value;};
    form.append(ui.field('Start TC',tc));

    const ta=task(ui.el('textarea'),'notes-input');
    ta.rows=4;
    ta.placeholder='One note per line:\n0:01-0:02 cut this\n0:00 title should read "New Title"';
    ta.value=s.notesText;ta.oninput=()=>{s.notesText=ta.value;};
    form.append(ta);

    const fileInp=ui.el('input');fileInp.type='file';fileInp.accept='.txt,.csv,.tsv,.srt,.vtt,.edl';fileInp.hidden=true;
    fileInp.onchange=()=>{const f=fileInp.files?.[0];if(f)loadFile(f);fileInp.value='';};
    const loadBtn=task(ui.btn('Load notes file','media',()=>fileInp.click(),'Load file','notes-chip'),'notes-load-file');
    const readBtn=task(ui.btn('Read notes','search',()=>runReview(),'Read notes','commit'),'notes-read');
    readBtn.disabled=s.busy;
    form.append(fileInp,ui.row(readBtn,loadBtn));
    wrap.append(form);

    if(s.review){
     const counts=s.review.counts||{};
     const sum=ui.el('div','notes-card');
     const metrics=ui.el('div','notes-metrics');
     for(const [k,v] of [['Ready',counts.ready||0],['Questions',counts.questions||0],['Conflicts',counts.conflicts||0],['Approved',s.appliedIds.size]]){
      const m=ui.el('div','notes-metric');m.append(ui.el('small','',k),ui.el('strong','',String(v)));metrics.append(m);
     }
     sum.append(metrics);
     const actionRow=ui.el('div','notes-chips');
     const reread=task(ui.btn('Re-read on current cut','loop',()=>runReview({writtenFor:s.baseMovieSnapshot}),'Re-read on current cut','notes-chip'),'notes-reread');
     reread.disabled=s.busy;
     actionRow.append(reread);
     if(s.appliedIds.size>0){
      const undoAll=task(ui.btn('Undo all approved','close',()=>runApply('Undid all notes',{undo:'all'}),'Undo all','notes-chip'),'notes-undo-all');
      undoAll.disabled=s.busy;
      actionRow.append(undoAll);
     }
     sum.append(actionRow);
     if(s.review.hints?.length){
      const hints=ui.el('details','tool-more');hints.append(ui.el('summary','','Hints ('+s.review.hints.length+')'));
      s.review.hints.slice(0,12).forEach(h=>hints.append(ui.el('p','muted notes-note',h)));
      sum.append(hints);
     }
     wrap.append(sum);

     (s.review.proposals||[]).forEach(p=>{
      const id=String(p.id||'');
      const isApproved=s.appliedIds.has(id);
      const dispStatus=isApproved?'approved':(p.status||'nothing_to_do');
      const card=ui.el('div','notes-card'+(dispStatus==='withdrawn'||dispStatus==='nothing_to_do'?' muted-card':''));
      const head=ui.el('div','notes-card-head');
      head.append(ui.el('strong','','Note '+id),badge(badgeKind(dispStatus),STATUS_LABEL[dispStatus]||dispStatus));
      card.append(head);

      const orig=noteTextByNum(p.note);
      if(orig.text){
       card.append(ui.el('p','notes-quote',(orig.author?orig.author+': ':'')+orig.text));
      }
      if(p.moment&&Number.isFinite(Number(p.moment.from))){
       const jumpBtn=task(ui.btn('Jump to note '+id,'play',()=>ui.showAt(Math.max(0,Math.round(Number(p.moment.from))),true),p.moment.timecode||clock(p.moment.start),'notes-chip'),'notes-jump-'+id);
       card.append(ui.row(jumpBtn));
      }

      if(isApproved){
       const ch=(s.appliedRes?.changes||[]).find(c=>String(c.id)===id);
       if(ch){
        card.append(ui.el('p','notes-note',ch.change||p.summary||''));
        if(ch.before?.text||ch.after?.text){
         card.append(ui.el('p','muted notes-note',(ch.before?.text||'')+' → '+(ch.after?.text||'')));
        }
       }else if(p.summary){
        card.append(ui.el('p','notes-note',p.summary));
       }
       const undoBtn=task(ui.btn('Undo note '+id,'close',()=>runApply('Undid note '+id,{undo:[id]}),'Undo','notes-chip'),'notes-undo-'+id);
       undoBtn.disabled=s.busy;
       card.append(ui.row(undoBtn));
      }else if(p.status==='ready'&&p.edit){
       if(p.summary)card.append(ui.el('p','notes-note',p.summary));
       // Mandatory check block shown ABOVE every individual Approve button.
       const chk=p.check||{};
       const box=ui.el('div','notes-check');
       box.append(ui.el('strong','','Check before approving'));
       if(chk.time)box.append(ui.el('span','','Time: '+chk.time));
       if(chk.goes)box.append(ui.el('span','',chk.goes));
       (chk.warnings||[]).forEach(w=>box.append(ui.el('span','notes-err','Warning: '+w)));
       if(p.conflicts_with?.length){
        box.append(ui.el('span','notes-err','Conflicts with note(s): '+p.conflicts_with.join(', ')));
       }
       if(chk.notes?.length){
        box.append(ui.el('span','muted','Also check note(s): '+chk.notes.join(', ')));
       }
       if(chk.unread_lines?.length){
        box.append(ui.el('span','muted','Unread line(s): '+chk.unread_lines.join(', ')));
       }
       card.append(box);
       const appBtn=task(ui.btn('Approve note '+id,'check',()=>runApply('Applied note '+id,{approve:[id]}),'Approve','commit'),'notes-approve-'+id);
       appBtn.disabled=s.busy;
       card.append(ui.row(appBtn));
      }else if(p.status==='question'){
       if(p.question)card.append(ui.el('p','notes-note',p.question));
       const aRow=ui.el('div','notes-answer-row');
       const inp=task(ui.el('input'),'notes-answer-input-'+id);
       inp.placeholder='Answer…';inp.value=s.draftAnswers[id]||'';
       inp.oninput=()=>{s.draftAnswers[id]=inp.value;};
       const send=task(ui.btn('Answer note '+id,null,()=>{
        const txt=String(s.draftAnswers[id]||'').trim();
        if(!txt)return;
        s.answers={...s.answers,[id]:txt};
        runReview();
       },'Answer','notes-chip'),'notes-answer-'+id);
       send.disabled=s.busy;
       aRow.append(inp,send);
       card.append(aRow);
       const quick=ui.el('div','notes-chips');
       if(p.suggested){
        const yesB=task(ui.btn('Yes to note '+id,'check',()=>{s.answers={...s.answers,[id]:'yes'};runReview();},'Yes','notes-chip'),'notes-yes-'+id);
        yesB.disabled=s.busy;
        quick.append(yesB);
       }
       const noB=task(ui.btn('Dismiss note '+id,'close',()=>{s.answers={...s.answers,[id]:'no'};runReview();},'Dismiss','notes-chip'),'notes-dismiss-'+id);
       noB.disabled=s.busy;
       quick.append(noB);
       card.append(quick);
      }else{
       if(p.summary)card.append(ui.el('p','muted notes-note',p.summary));
      }
      wrap.append(card);
     });
    }
   }else{
    if(!s.appliedRes){
     const empty=ui.el('div','notes-card');
     empty.append(ui.el('strong','','No changes applied yet'),ui.el('p','muted notes-note','Approve individual notes in the Notes tab to build a reversible change report.'));
     wrap.append(empty);
    }else{
     const r=s.appliedRes;
     const sum=ui.el('div','notes-card');
     const head=ui.el('div','notes-card-head');
     head.append(ui.el('strong','','Change report'),badge('ok',(r.applied?.length||0)+' applied'));
     sum.append(head);
     const metrics=ui.el('div','notes-metrics');
     const beforeS=clock(r.seconds_before),afterS=clock(r.seconds_after);
     for(const [k,v] of [['Before',beforeS],['After',afterS],['Applied',r.applied?.length||0],['Open',r.still_open?.length||0]]){
      const m=ui.el('div','notes-metric');m.append(ui.el('small','',k),ui.el('strong','',String(v)));metrics.append(m);
     }
     sum.append(metrics);
     const btns=ui.el('div','notes-chips');
     btns.append(
      task(ui.btn('Save TXT report','export',()=>saveReport('txt'),'Save TXT','notes-chip'),'notes-save-txt'),
      task(ui.btn('Save CSV report','export',()=>saveReport('csv'),'Save CSV','notes-chip'),'notes-save-csv'),
     );
     sum.append(btns);
     wrap.append(sum);

     (r.changes||[]).forEach(ch=>{
      const cCard=ui.el('div','notes-card');
      const chHead=ui.el('div','notes-card-head');
      chHead.append(ui.el('strong','','Note '+ch.id),badge('ok',ch.kind||'change'));
      cCard.append(chHead);
      if(ch.change)cCard.append(ui.el('p','notes-note',ch.change));
      if(ch.before?.text||ch.after?.text){
       cCard.append(ui.el('p','muted notes-note',(ch.before?.text||'')+' → '+(ch.after?.text||'')));
      }
      wrap.append(cCard);
     });

     if(r.report_text){
      const more=ui.el('details','tool-more');more.append(ui.el('summary','','Plain-text audit log'));
      more.append(ui.el('pre','notes-report-pre',r.report_text));
      wrap.append(more);
     }
    }
   }

   if(held)((key&&wrap.querySelector('[data-task="'+key+'"]'))||wrap.querySelector('button:not([hidden]):not(:disabled)'))?.focus({preventScroll:true});
   else if(first)wrap.parentElement.scrollTop=0;
  };

  s.draw=draw;
  ui.panel('notes-assist','Review notes',wrap,cleanup);
  draw();
 }

 const draw=()=>{session?.draw?.();};
 const edited=()=>{session?.draw?.();};
 const reset=()=>{session=null;};
 const keys=()=>false;

 return {install,open,draw,edited,reset,keys,model};
})();
if(typeof module!=='undefined'&&module.exports)module.exports=notesAssist;
