'use strict';
// Offline speaker diarization, naming, turn corrections, and exports via media-speakers.
// Speakers files stay private inside the job folder; naming always requires explicit confirmation.
const speakersAssist=(()=>{
 const M=typeof movieModel!=='undefined'?movieModel:null;
 const TOOL='find-speakers';
 const SPEAKER_MARKER_RE=/^(?:Speaker|Check speaker): /;
 const SPEAKER_COLORS=['#60a5fa','#f59e0b','#34d399','#f472b6','#a78bfa','#fb7185'];
 const RELIABILITY_LABELS={clear:'Clear',mixed:'Mixed',poor:'Poor'};

 const round1=v=>{const r=Math.round((Number(v)||0)*10)/10;return r===0?0:r;};
 const round2=v=>{const r=Math.round((Number(v)||0)*100)/100;return r===0?0:r;};
 const clamp=(n,lo,hi)=>Math.max(lo,Math.min(hi,n));
 const clock=s=>{const n=Math.max(0,Number(s)||0),m=Math.floor(n/60);return m+':'+(n%60).toFixed(1).padStart(4,'0');};
 const mediaPayload=a=>({id:a.id,grant:a.grant||'',size:a.size??null,modified:a.modified||null});

 const isAudioClip=(c,a)=>{
  if(!c||!a||a.offline||c.speed===0||c.reverse||c.detached)return false;
  if(c.kind==='audio'&&a.kind==='audio')return true;
  if(c.kind==='video'&&a.kind==='video'&&Array.isArray(a.audio)&&a.audio.length>0)return true;
  return false;
 };

 function speakerColor(id){
  if(typeof id!=='string'||!id.length)return SPEAKER_COLORS[0];
  let idx=0;
  for(let i=0;i<id.length;i++)idx=idx*26+(id.charCodeAt(i)-65);
  return SPEAKER_COLORS[Math.abs(idx)%SPEAKER_COLORS.length];
 }

 function buildDiarizeRequest(clip,asset,opts={}){
  if(!isAudioClip(clip,asset))throw Error('Select a clip with sound first.');
  const settings={
   track:clamp(Math.floor(Number(clip.audioTrack)||0),0,63),
   overlap:opts.overlap!==false,
  };
  if(opts.people!==''&&opts.people!=null){
   const n=Math.floor(Number(opts.people));
   if(!Number.isFinite(n)||n<1||n>6)throw Error('Choose between 1 and 6 people.');
   settings.people=n;
  }
  if(opts.pause!==''&&opts.pause!=null&&Number.isFinite(Number(opts.pause))){
   settings.pause=round2(clamp(Number(opts.pause),0,3));
  }
  if(opts.join!==''&&opts.join!=null&&Number.isFinite(Number(opts.join))){
   settings.join=round2(clamp(Number(opts.join),0.3,3));
  }
  const uuidRe=/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
  if(opts.previous_job_id){
   if(!uuidRe.test(opts.previous_job_id))throw Error('Invalid earlier speakers reference.');
   settings.previous_job_id=opts.previous_job_id;
  }
  if(opts.words_job_id){
   if(!uuidRe.test(opts.words_job_id))throw Error('Invalid transcript reference.');
   settings.words_job_id=opts.words_job_id;
  }
  return {tool:TOOL,media:mediaPayload(asset),settings};
 }

 function buildEditRequest(jobId,result,changes){
  if(!jobId||!result?.analysis||!(result?.revision>=1))throw Error('Run Find speakers first.');
  if(!Array.isArray(changes)||!changes.length)throw Error('Choose a change to apply.');
  return {id:jobId,analysis:result.analysis,revision:result.revision,changes};
 }

 function speakerLabel(result,id){
  const s=(result?.speakers||[]).find(x=>x.id===id);
  return s?.label||s?.name||('Speaker '+id);
 }

 function speakerMarkersForClip(clip,result,fps){
  if(!clip||!result||!(fps>0))return [];
  const srcStart=Number(clip.src)||0,speed=clip.speed??1;
  if(!(speed>0)||clip.reverse)return [];
  const cEnd=clip.at+clip.n;
  const seen=new Set(),out=[];
  for(const t of result.turns||[]){
   const sec=Number(t.start);
   if(!Number.isFinite(sec))continue;
   const frame=Math.round(clip.at+(sec-srcStart)*fps/speed);
   if(frame<clip.at||frame>=cEnd)continue;
   const name=(t.check?'Check speaker: ':'Speaker: ')+speakerLabel(result,t.speaker);
   const key=frame+'|'+name;
   if(seen.has(key))continue;
   seen.add(key);out.push({at:frame,name});
  }
  return out.sort((a,b)=>a.at-b.at);
 }

 function applySpeakerMarkersToMovie(data,clipId,result,opts={}){
  if(!M)throw Error('Movie model unavailable.');
  const fps=M.rate(data.rate),clip=M.get(data.clips,clipId);
  M.require(clip,'Select a clip with sound first.');
  const next=speakerMarkersForClip(clip,result,fps);
  const cEnd=M.end(clip);
  let removedCount=0;
  let kept=(data.markers||[]).slice();
  if(opts.replaceExisting!==false){
   kept=kept.filter(m=>{
    const hit=m.at>=clip.at&&m.at<cEnd&&SPEAKER_MARKER_RE.test(m.name||'');
    if(hit)removedCount++;
    return !hit;
   });
  }
  const taken=new Set(kept.map(m=>m.at+'|'+m.name));
  let addedCount=0;
  for(const m of next){
   const k=m.at+'|'+m.name;
   if(taken.has(k))continue;
   kept.push({id:M.uid(),at:m.at,name:m.name});
   addedCount++;
  }
  data.markers=kept.sort((a,b)=>a.at-b.at);
  M.validate(data);
  return {addedCount,removedCount};
 }

 const model={
  TOOL,SPEAKER_MARKER_RE,SPEAKER_COLORS,RELIABILITY_LABELS,
  isAudioClip,speakerColor,buildDiarizeRequest,buildEditRequest,
  speakerLabel,speakerMarkersForClip,applySpeakerMarkersToMovie,
 };

 // --- Live UI panel -----------------------------------------------------------
 let T=null,ui=null,session=null;
 const task=(b,key)=>{b.dataset.task=key;return b;};
 const openJob=j=>['queued','running'].includes(j?.status);

 const savedOpts={people:'',overlap:true,pause:'0.3',join:'1.0',useWords:true,keepEdits:true};

 function install(tools,api){T=tools;ui=api;}

 function open(id=null){
  if(!ui||!T)return;
  T.keep([],T.who());
  let clipId=id;
  if(!clipId){
   const pick=[ui.selected(),...ui.under()].filter(Boolean).find(c=>isAudioClip(c,ui.media(c)));
   clipId=pick?.id||null;
  }
  const c=clipId?ui.clip(clipId):null,a=c&&ui.media(c);
  if(!isAudioClip(c,a))throw Error('Select a clip with sound on the timeline first.');

  const wrap=ui.body();wrap.classList.add('tool-sheet','speakers-sheet');
  const s={
   wrap,clipId:c.id,assetId:a.id,movie:ui.movie(),mark:T.stamp(a),
   drawn:'',undoAt:null,filter:'all',speakerFilter:'',limit:60,
   expandedTurn:null,moveTo:'',editingName:null,joining:null,match:null,
   exportFmt:'text',editBusy:false,matchBusy:false,editErr:'',
   line:null,meter:null,time:null,goFront:null,
  };
  const cleanup=()=>{if(session===s)session=null;};
  session=s;

  const findDone=asset=>asset?T.of(TOOL,asset.id).filter(j=>j.status==='done'&&T.matches(j.source,asset.size,asset.modified)).at(-1)||null:null;
  const findLast=asset=>asset?T.of(TOOL,asset.id).at(-1)||null:null;
  const findWords=(clip,asset)=>{
   if(!clip||!asset)return null;
   const track=clip.audioTrack||0;
   return T.of('words',asset.id+'#'+track).concat(track===0?T.of('words',asset.id):[])
    .filter(j=>j.status==='done'&&T.matches(j.source,asset.size,asset.modified)).at(-1)||null;
  };

  async function runEdit(done,changes,okMsg){
   if(s.editBusy)return;
   s.editBusy=true;s.editErr='';draw();
   try{
    const req=buildEditRequest(done.id,done.result,changes);
    const res=await T.ask('speakers-edit',req,T.who());
    if(res?.job)T.keep([res.job],T.who());
    s.editingName=null;s.joining=null;s.match=null;
    const notice=(res?.changed||[]).find(ch=>ch?.notice)?.notice;
    if(notice)toast(notice);
    else if(okMsg)toast(okMsg);
   }catch(e){
    s.editErr=String(e.message||e);
   }finally{
    s.editBusy=false;
    if(session===s)draw();
   }
  }

  async function runMatch(done,turn,to){
   if(s.matchBusy)return;
   s.matchBusy=true;s.editErr='';draw();
   try{
    const data=await T.ask('speakers-match',{id:done.id,turn:turn.id,to},T.who());
    s.match={turnId:turn.id,to,data};
   }catch(e){
    s.editErr=String(e.message||e);
   }finally{
    s.matchBusy=false;
    if(session===s)draw();
   }
  }

  function drawBusy(away){
   const box=ui.el('div','tool-busy');
   s.line=ui.el('p','tool-line strong');ui.attr(s.line,'role','status');
   s.meter=ui.el('progress');s.meter.max=1;ui.attr(s.meter,'aria-label','Speakers progress');
   s.time=ui.el('p','tool-line');
   s.goFront=ui.btn('Show it','list',()=>{const f=T.progress(TOOL,s.assetId).front;if(f)return T.reveal(f);},'Show it');
   const busyRow=ui.row();
   if(!away)busyRow.append(task(ui.btn('Cancel','close',()=>T.stop(TOOL,s.assetId),'Cancel'),'stop'));
   busyRow.append(s.goFront);
   box.append(s.line,s.meter,s.time,busyRow,ui.el('p','tool-line small','You can close this and keep editing.'));
   wrap.append(box);
  }

  const draw=()=>{
   if(!wrap.isConnected){cleanup();return;}
   if(ui.movie()!==s.movie){cleanup();ui.close();return;}

   const clip=s.clipId&&ui.clip(s.clipId);
   const asset=clip&&ui.media(clip)||ui.asset(s.assetId);
   const working=T.busy(TOOL,s.assetId);
   const activeJob=T.latest(TOOL,s.assetId);
   const away=!!(activeJob&&activeJob.elsewhere&&openJob(activeJob));
   const startErr=T.problem(TOOL,s.assetId);
   const done=findDone(asset);
   const last=findLast(asset);
   const wordsJob=findWords(clip,asset);

   const sig=[
    s.clipId||'',s.assetId||'',s.undoAt===ui.revision(),working,away,startErr,
    done?.id||'',done?.result?.revision||0,last?.id||'',last?.status||'',
    wordsJob?.id||'',s.filter,s.speakerFilter,s.limit,s.expandedTurn||'',s.moveTo,
    JSON.stringify(s.editingName),JSON.stringify(s.joining),
    s.match?s.match.turnId+':'+s.match.to+':'+(s.match.data?.matches?.length||0):'',
    s.exportFmt,s.editBusy,s.matchBusy,s.editErr,
    JSON.stringify(savedOpts),
   ].join('|');

   if(s.drawn!==sig){
    const held=wrap.contains(document.activeElement)?document.activeElement:null;
    const key=held?.dataset.task,first=!s.drawn;
    s.drawn=sig;s.line=null;s.meter=null;s.time=null;s.goFront=null;
    wrap.replaceChildren();

    const form=ui.el('div','speakers-form');
    form.append(ui.field('People',task(ui.choice('People',[
     ['','Auto · 1–6'],
     ['1','1 person'],
     ['2','2 people'],
     ['3','3 people'],
     ['4','4 people'],
     ['5','5 people'],
     ['6','6 people'],
    ],savedOpts.people,v=>{savedOpts.people=v;draw();}),'speakers-people')));

    const more=ui.el('details','tool-more');more.append(ui.el('summary','','Options'));
    const addCb=(lbl,val,fn,k)=>{
     const l=ui.el('label','tool-place'),cb=task(ui.el('input'),k);cb.type='checkbox';cb.checked=val;
     cb.onchange=()=>{fn(cb.checked);draw();};l.append(cb,ui.el('span','',lbl));more.append(l);
    };
    addCb('Allow overlapping speech',savedOpts.overlap,v=>{savedOpts.overlap=v;},'speakers-overlap');
    const pIn=ui.el('input');pIn.type='number';pIn.min='0';pIn.max='3';pIn.step='0.1';pIn.value=savedOpts.pause;
    pIn.onchange=()=>{savedOpts.pause=pIn.value;draw();};
    more.append(ui.field('Pause split (s)',pIn));
    const jIn=ui.el('input');jIn.type='number';jIn.min='0.3';jIn.max='3';jIn.step='0.1';jIn.value=savedOpts.join;
    jIn.onchange=()=>{savedOpts.join=jIn.value;draw();};
    more.append(ui.field('Join sensitivity',jIn));
    if(wordsJob)addCb('Attach transcript words',savedOpts.useWords,v=>{savedOpts.useWords=v;},'speakers-words');
    if(done)addCb('Keep names & edits',savedOpts.keepEdits,v=>{savedOpts.keepEdits=v;},'speakers-keep');
    form.append(more);
    wrap.append(form);

    const runFind=()=>{
     const cNow=ui.clip(s.clipId),aNow=cNow&&ui.media(cNow);
     const req=buildDiarizeRequest(cNow,aNow,{
      people:savedOpts.people,
      overlap:savedOpts.overlap,
      pause:savedOpts.pause,
      join:savedOpts.join,
      previous_job_id:done&&savedOpts.keepEdits?done.id:null,
      words_job_id:wordsJob&&savedOpts.useWords?wordsJob.id:null,
     });
     s.editingName=null;s.joining=null;s.match=null;s.editErr='';
     return T.start(TOOL,aNow.id,req);
    };

    if(working){
     drawBusy(away);
    }else{
     const goLabel=done?'Find again':'Find speakers';
     const goBtn=task(ui.btn(goLabel,'audio',runFind,goLabel,done?'':'commit'),'analyze-speakers');
     goBtn.disabled=!isAudioClip(clip,asset);
     const row=ui.row(goBtn);
     if(s.undoAt===ui.revision())row.append(task(ui.btn('Undo','back',()=>{ui.undo();draw();},'Undo'),'undo-speakers'));
     wrap.append(row);
    }

    if(!working&&(startErr||last&&last!==done&&last.status!=='done')){
     const text=startErr||(last.status==='cancelled'?'Cancelled. Nothing was changed.':last.error||'This did not finish.');
     const p=ui.el('p','tool-line strong',text);ui.attr(p,'role','status');wrap.append(p);
    }

    if(s.editErr){
     const p=ui.el('p','tool-line strong',s.editErr);ui.attr(p,'role','status');wrap.append(p);
    }

    if(done&&!working){
     const r=done.result,card=ui.el('div','speakers-card');
     const spList=r.speakers||[],turns=r.turns||[];
     const rel=r.reliability||{level:'mixed',reasons:[],note:''};
     const levelLbl=RELIABILITY_LABELS[rel.level]||'Mixed';
     const head=ui.el('div','speakers-card-head');
     head.append(ui.el('span','speakers-badge'+(rel.level==='clear'?'':' warn'),levelLbl));
     head.append(ui.el('span','speakers-meta',spList.length+' speaker'+(spList.length===1?'':'s')+' · '+turns.length+' turn'+(turns.length===1?'':'s')));
     card.append(head);

     if(rel.reasons?.length){
      const ul=ui.el('ul','tool-list');
      for(const reason of rel.reasons)ul.append(ui.el('li','',reason));
      card.append(ul);
     }

     // Speaker roster with inline Name (confirmed) and Join editors.
     if(spList.length){
      const roster=ui.el('div','speakers-roster');
      for(const sp of spList){
       const item=ui.el('div','speakers-row');
       const top=ui.el('div','speakers-row-top');
       const dot=ui.el('span','speakers-dot');dot.style.background=speakerColor(sp.id);
       const info=ui.el('div','speakers-row-info');
       info.append(
        ui.el('strong','',sp.label||('Speaker '+sp.id)),
        ui.el('small','muted',round1(sp.seconds)+'s · '+sp.turns+' turn'+(sp.turns===1?'':'s')),
       );
       const btns=ui.el('div','speakers-row-btns');
       const nmBtn=task(ui.btn('Name '+sp.id,null,()=>{
        s.joining=null;
        s.editingName=s.editingName?.speakerId===sp.id?null:{speakerId:sp.id,value:sp.name||''};
        draw();
       },'Name','speakers-mini'),'edit-name-'+sp.id);
       btns.append(nmBtn);
       if(spList.length>=2){
        const jnBtn=task(ui.btn('Join '+sp.id,null,()=>{
         s.editingName=null;
         const other=spList.find(x=>x.id!==sp.id);
         s.joining=s.joining?.speakerId===sp.id?null:{speakerId:sp.id,into:other?.id||''};
         draw();
        },'Join','speakers-mini'),'join-open-'+sp.id);
        btns.append(jnBtn);
       }
       top.append(dot,info,btns);
       item.append(top);

       if(s.editingName?.speakerId===sp.id){
        const ed=ui.el('div','speakers-inline');
        const inp=task(ui.el('input'),'input-name-'+sp.id);
        inp.type='text';inp.maxLength=80;inp.placeholder='Confirmed name';inp.value=s.editingName.value;
        inp.oninput=()=>{if(s.editingName)s.editingName.value=inp.value;};
        const row=ui.row(
         task(ui.btn('Confirm name for '+sp.id,'check',()=>{
          const v=inp.value.trim();
          if(!v){s.editErr='Enter a name to confirm.';draw();return;}
          runEdit(done,[{change:'name',speaker:sp.id,name:v,confirmed:true}],'Named '+sp.id+' as '+v);
         },'Confirm','commit'),'confirm-name-'+sp.id),
        );
        if(sp.name){
         row.append(task(ui.btn('Clear name for '+sp.id,'close',()=>{
          runEdit(done,[{change:'name',speaker:sp.id,name:null}],'Cleared name for '+sp.id);
         },'Clear'),'clear-name-'+sp.id));
        }
        row.append(task(ui.btn('Cancel naming '+sp.id,null,()=>{s.editingName=null;draw();},'Cancel'),'cancel-name-'+sp.id));
        ed.append(inp,row);
        item.append(ed);
       }

       if(s.joining?.speakerId===sp.id){
        const ed=ui.el('div','speakers-inline');
        const targets=spList.filter(x=>x.id!==sp.id).map(x=>[x.id,x.label||('Speaker '+x.id)]);
        const curInto=s.joining.into||targets[0]?.[0]||'';
        const sel=task(ui.choice('Join into',targets,curInto,v=>{if(s.joining)s.joining.into=v;}),'join-target-'+sp.id);
        const row=ui.row(
         task(ui.btn('Confirm join '+sp.id,'check',()=>{
          runEdit(done,[{change:'join',speaker:sp.id,into:curInto}],'Joined '+sp.id+' into '+curInto);
         },'Join','commit'),'confirm-join-'+sp.id),
         task(ui.btn('Cancel join '+sp.id,null,()=>{s.joining=null;draw();},'Cancel'),'cancel-join-'+sp.id),
        );
        ed.append(sel,row);
        item.append(ed);
       }

       roster.append(item);
      }
      card.append(roster);
     }

     // Turns review section.
     if(turns.length){
      const toCheck=turns.filter(t=>t.check).length;
      const tSec=ui.el('div','speakers-turns');
      const filterRow=ui.el('div','movie-segments speakers-filters');
      const allBtn=task(ui.btn('All turns',null,()=>{s.filter='all';draw();},'All ('+turns.length+')'),'filter-all');
      const chkBtn=task(ui.btn('Turns to check',null,()=>{s.filter='check';draw();},'To check ('+toCheck+')'),'filter-check');
      ui.attr(allBtn,'aria-pressed',s.filter==='all');
      ui.attr(chkBtn,'aria-pressed',s.filter==='check');
      filterRow.append(allBtn,chkBtn);
      tSec.append(filterRow);

      if(spList.length>=2){
       const sfOpts=[['','All speakers'],...spList.map(sp=>[sp.id,sp.label||('Speaker '+sp.id)])];
       tSec.append(task(ui.choice('Filter by speaker',sfOpts,s.speakerFilter,v=>{s.speakerFilter=v;s.limit=60;draw();}),'filter-speaker'));
      }

      const visible=turns.filter(t=>(s.filter==='all'||t.check)&&(!s.speakerFilter||t.speaker===s.speakerFilter));
      const shown=visible.slice(0,s.limit);
      const tList=ui.el('div','speakers-turn-list');
      for(const t of shown){
       const isExp=s.expandedTurn===t.id;
       const tWrap=ui.el('div','speakers-turn'+(isExp?' open':''));
       const dot=ui.el('span','speakers-dot');dot.style.background=speakerColor(t.speaker);
       const lbl=speakerLabel(r,t.speaker);
       const status=t.by==='person'?'Confirmed':t.check?'Check':'Auto';
       const headBtn=task(ui.btn(lbl+' '+clock(t.start)+'–'+clock(t.end)+' '+status,null,()=>{
        s.expandedTurn=isExp?null:t.id;
        s.match=null;
        const other=spList.find(x=>x.id!==t.speaker);
        s.moveTo=other?.id||'new';
        const cNow=ui.clip(s.clipId);
        if(cNow){
         const frame=Math.round(cNow.at+(Number(t.start)-(cNow.src||0))*ui.fps()/(cNow.speed??1));
         ui.showAt(clamp(frame,cNow.at,Math.max(cNow.at,M.end(cNow)-1)),true);
        }
        draw();
       },'','speakers-turn-btn'),'turn-'+t.id);
       const mainSpan=ui.el('span','speakers-turn-main');
       mainSpan.append(dot,ui.el('strong','',lbl),ui.el('small','muted',clock(t.start)+'–'+clock(t.end)));
       const tagSpan=ui.el('span','speakers-tag'+(t.check?' warn':''),status);
       headBtn.replaceChildren(mainSpan,tagSpan);
       tWrap.append(headBtn);

       if(isExp){
        const acts=ui.el('div','speakers-turn-acts');
        const moveOpts=[...spList.filter(x=>x.id!==t.speaker).map(x=>[x.id,x.label||('Speaker '+x.id)]),['new','New speaker']];
        const curTo=moveOpts.some(o=>o[0]===s.moveTo)?s.moveTo:moveOpts[0]?.[0]||'new';
        s.moveTo=curTo;
        const moveRow=ui.el('div','speakers-move-row');
        moveRow.append(task(ui.choice('Move turn to',moveOpts,curTo,v=>{s.moveTo=v;}),'move-target'));
        moveRow.append(task(ui.btn('Move turn','check',()=>{
         runEdit(done,[{change:'move',turns:[t.id],to:s.moveTo}],'Moved turn');
        },'Move'),'move-turn'));
        acts.append(moveRow);

        const cNow=ui.clip(s.clipId);
        const playSec=cNow?(cNow.src||0)+(ui.now()-cNow.at)*(cNow.speed??1)/Math.max(1,ui.fps()):-1;
        const canSplit=playSec>Number(t.start)+0.06&&playSec<Number(t.end)-0.06;
        const cfmBtn=task(ui.btn('Confirm turn','check',()=>{
          runEdit(done,[{change:'confirm',turns:[t.id]}],'Confirmed turn');
         },'Confirm'),'confirm-turn');
        cfmBtn.disabled=t.by==='person';
        const btnRow=ui.row(
         task(ui.btn(s.matchBusy?'Matching…':'Find similar','guide',()=>runMatch(done,t,curTo),'Find similar'),'match-turn'),
         cfmBtn,
        );
        const spBtn=task(ui.btn('Split turn at playhead','split',()=>{
         runEdit(done,[{change:'split',turn:t.id,at:round2(playSec)}],'Split turn');
        },'Split'),'split-turn');
        spBtn.disabled=!canSplit;
        const rmBtn=task(ui.btn('Remove turn','remove',()=>{
         runEdit(done,[{change:'remove',turns:[t.id]}],'Removed turn');
        },'Remove','tool-danger'),'remove-turn');
        btnRow.append(spBtn,rmBtn);
        acts.append(btnRow);

        if(s.match?.turnId===t.id&&s.match.data){
         const md=s.match.data;
         const mBox=ui.el('div','speakers-match');
         const nMatch=md.matches?.length||0,nUnsure=md.unsure?.length||0;
         mBox.append(ui.el('p','tool-line strong',nMatch+' similar turn'+(nMatch===1?'':'s')+(md.seconds?' · '+round1(md.seconds)+'s':'')));
         if(nUnsure)mBox.append(ui.el('p','tool-line small',nUnsure+' unsure turn'+(nUnsure===1?'':'s')+' left out.'));
         const applyMatchBtn=task(ui.btn('Move all matching turns','check',()=>{
          runEdit(done,[md.change],'Moved '+(nMatch+1)+' turn'+(nMatch===0?'':'s'));
         },'Move all',nMatch?'commit':''),'apply-match');
         applyMatchBtn.disabled=!nMatch;
         mBox.append(ui.row(
          applyMatchBtn,
          task(ui.btn('Dismiss match preview',null,()=>{s.match=null;draw();},'Dismiss'),'dismiss-match'),
         ));
         acts.append(mBox);
        }
        tWrap.append(acts);
       }
       tList.append(tWrap);
      }
      tSec.append(tList);
      if(visible.length>shown.length){
       tSec.append(task(ui.btn('Show more turns',null,()=>{s.limit+=60;draw();},'Show '+(visible.length-shown.length)+' more'),'turns-more'));
      }
      card.append(tSec);
     }

     // Timeline markers & export.
     const actions=ui.el('div','color-actions');
     if(turns.length){
      actions.append(ui.row(task(ui.btn('Add speaker markers','mark',()=>{
       let outcome=null;
       ui.edit('Add speaker markers',d=>{outcome=applySpeakerMarkersToMovie(d,s.clipId,r,{replaceExisting:true});});
       s.undoAt=ui.revision();
       toast('Added '+outcome.addedCount+' speaker marker'+(outcome.addedCount===1?'':'s')+' · Ctrl+Z to undo');
       draw();
      },'Add speaker markers','commit'),'apply-speaker-markers')));
     }
     const expOpts=[['text','Text (.txt)'],['table','CSV (.csv)'],['rttm','RTTM (.rttm)']];
     if(r.words>0){expOpts.push(['captions','WebVTT (.vtt)'],['words','Words (.json)']);}
     if(!expOpts.some(o=>o[0]===s.exportFmt))s.exportFmt='text';
     const expRow=ui.el('div','speakers-export-row');
     expRow.append(task(ui.choice('Export format',expOpts,s.exportFmt,v=>{s.exportFmt=v;}),'export-format'));
     expRow.append(task(ui.btn('Export speakers','export',async()=>{
      try{
       const res=await T.ask('speakers-export',{id:done.id,format:s.exportFmt},T.who());
       if(res?.saved)toast('Exported speakers');
      }catch(e){s.editErr=String(e.message||e);draw();}
     },'Export'),'export-speakers'));
     actions.append(expRow);
     card.append(actions);

     if(rel.note)card.append(ui.el('p','tool-line small',rel.note));
     wrap.append(card);
    }

    if(held)((key&&wrap.querySelector('[data-task="'+key+'"]'))||wrap.querySelector('button:not([hidden]):not(:disabled)'))?.focus({preventScroll:true});
    else if(first)wrap.parentElement.scrollTop=0;
   }

   if(s.line){
    const p=away?{line:'Another Studio window is working on this.',time:'',value:null,front:null}:T.progress(TOOL,s.assetId);
    if(s.line.textContent!==p.line)s.line.textContent=p.line;
    s.time.textContent=p.time;s.time.hidden=!p.time;
    s.goFront.hidden=!p.front;
    s.meter.hidden=p.value==null;if(p.value!=null)s.meter.value=p.value;
   }
  };

  s.draw=draw;
  ui.panel('speakers-assist','Speakers',wrap,cleanup);
  draw();
  T.look().then(()=>{if(session===s)draw();}).catch(()=>{});
 }

 function openHere(){
  const list=[ui.selected(),...ui.under()].filter(Boolean);
  const c=list.find(x=>isAudioClip(x,ui.media(x)));
  if(!c)throw Error('Select a clip with sound on the timeline first.');
  ui.select(c.id);
  return open(c.id);
 }

 const shows=(subject,tool)=>!!(session?.wrap.isConnected&&session.assetId===subject&&tool===TOOL);
 const draw=()=>{session?.draw?.();};
 const edited=()=>{session?.draw?.();};
 const reset=()=>{session=null;};
 const keys=()=>false;

 return {install,open,openHere,shows,draw,edited,reset,keys,model};
})();
if(typeof module!=='undefined'&&module.exports)module.exports=speakersAssist;
