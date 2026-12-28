'use strict';
// Rough assemblies via media-assemble: Script, Selects, Multicam, Highlights, and Social.
// Zero innerHTML. Never sends raw filesystem paths; opens accepted cuts as new edit tabs.
const assembleAssist=(()=>{
 const PRESETS=[
  ['script-assembly','Script'],
  ['selects','Selects'],
  ['multicam','Multicam'],
  ['highlights','Highlights'],
  ['social','Social'],
 ];
 const RATES=['24000/1001','24','25','30000/1001','30','48','50','60000/1001','60','100','120'];
 const clock=s=>{const n=Math.max(0,Number(s)||0),m=Math.floor(n/60);return m+':'+(n%60).toFixed(1).padStart(4,'0');};
 const rateNum=v=>{const [a,b]=String(v||'30').split('/');return Number(a)/Number(b||1);};
 const safeId=s=>{const clean=String(s||'').replace(/[^a-zA-Z0-9_-]/g,'').slice(0,24);return clean||'id';};
 const uid=(prefix='as')=>prefix+'_'+Math.random().toString(36).slice(2,10)+Date.now().toString(36).slice(-4);

 function stripAssetPath(a){
  if(!a||typeof a!=='object')return null;
  const out={id:a.id,name:a.name||a.fileName||'Clip',grant:a.grant||'',size:a.size,modified:a.modified};
  if(Number.isFinite(a.duration)&&a.duration>0)out.duration=a.duration;
  return out;
 }

 // Extract timed words from caption/title clips on the current timeline as a fallback
 // when a media clip does not yet have a saved transcription job in this project.
 function extractCaptionWords(data,clipFilter){
  if(!data||!Array.isArray(data.clips))return [];
  const fps=rateNum(data.rate)||30;
  const words=[];
  const caps=data.clips
   .filter(c=>(c.kind==='caption'||c.kind==='title')&&String(c.text||'').trim())
   .sort((a,b)=>(a.at||0)-(b.at||0));
  for(const c of caps){
   const start=Math.max(0,(Number(c.at)||0)/fps);
   const end=Math.max(start+0.05,((Number(c.at)||0)+(Number(c.n)||1))/fps);
   if(clipFilter){
    const cStart=Math.max(0,(Number(clipFilter.at)||0)/fps);
    const cEnd=Math.max(cStart,((Number(clipFilter.at)||0)+(Number(clipFilter.n)||0))/fps);
    if(end<=cStart||start>=cEnd)continue;
    const rawTokens=String(c.text).trim().split(/\s+/).filter(Boolean);
    if(!rawTokens.length)continue;
    const s0=Math.max(start,cStart),e0=Math.min(end,cEnd),step=(e0-s0)/rawTokens.length;
    const baseSrc=Number(clipFilter.src)||0;
    rawTokens.forEach((tok,i)=>{
     words.push({text:tok,start:Math.round((baseSrc+s0-cStart+i*step)*1000)/1000,end:Math.round((baseSrc+s0-cStart+(i+1)*step)*1000)/1000});
    });
    continue;
   }
   const rawTokens=String(c.text).trim().split(/\s+/).filter(Boolean);
   if(!rawTokens.length)continue;
   const step=(end-start)/rawTokens.length;
   rawTokens.forEach((tok,i)=>{
    words.push({text:tok,start:Math.round((start+i*step)*1000)/1000,end:Math.round((start+(i+1)*step)*1000)/1000});
   });
  }
  return words;
 }

 function parseScriptBeats(raw){
  const lines=String(raw||'').split(/\r?\n/).map(l=>l.trim()).filter(Boolean);
  return lines.map((line,idx)=>{
   const m=line.match(/^([A-Z][A-Z0-9 _-]{0,24}):\s*(.+)$/);
   if(m){
    const lead=m[1].trim().toUpperCase(),rest=m[2].trim();
    if(['SHOT','ACTION','PICTURE','B-ROLL','BROLL'].includes(lead)){
     return {id:'beat-'+(idx+1),kind:'picture',text:rest};
    }
    return {id:'beat-'+(idx+1),kind:'spoken',speaker:m[1].trim(),text:rest};
   }
   return {id:'beat-'+(idx+1),kind:'spoken',text:line};
  });
 }

 // Each line: `Speaker: 0.0-4.2` or `Speaker, 0.0, 4.2`
 function parseTurnsText(raw){
  const out=[];
  for(const line of String(raw||'').split(/\r?\n/)){
   const s=line.trim();
   if(!s)continue;
   const m=s.match(/^([^:,]+)[:,]\s*([0-9]+(?:\.[0-9]+)?)\s*(?:[-–]|,)\s*([0-9]+(?:\.[0-9]+)?)$/);
   if(!m)throw Error('Use "Speaker: 0.0-4.0" on each turn line.');
   const speaker=m[1].trim(),start=Number(m[2]),end=Number(m[3]);
   if(!speaker||!Number.isFinite(start)||!Number.isFinite(end)||start<0||end<=start){
    throw Error('Each turn needs a speaker and end > start.');
   }
   out.push({speaker,start,end});
  }
  return out;
 }

 function rateLabelFromFps(fps){
  if(Array.isArray(fps)&&fps.length===2&&fps[1]>0){
   const exact=fps[1]===1?String(fps[0]):fps[0]+'/'+fps[1];
   if(RATES.includes(exact))return exact;
   const val=fps[0]/fps[1];
   return RATES.reduce((best,r)=>Math.abs(rateNum(r)-val)<=Math.abs(rateNum(best)-val)?r:best,'30');
  }
  const val=Number(fps)||30;
  return RATES.reduce((best,r)=>Math.abs(rateNum(r)-val)<=Math.abs(rateNum(best)-val)?r:best,'30');
 }

 function buildAssembleRequest(preset,data,opts={}){
  if(!PRESETS.some(([k])=>k===preset))throw Error('Choose a supported assembly mode.');
  if(!data||!Array.isArray(data.assets))throw Error('Open a movie first.');
  const assetMap=new Map(data.assets.filter(a=>a&&a.id).map(a=>[a.id,a]));
  const selectedIds=(Array.isArray(opts.assetIds)?opts.assetIds:[]).filter(id=>assetMap.has(id));
  const eligible=selectedIds.length
   ?selectedIds.map(id=>assetMap.get(id))
   :data.assets.filter(a=>a&&!a.offline&&a.grant&&['video','audio'].includes(a.kind));
  if(!eligible.length)throw Error('Add at least one online video or audio clip first.');

  const clipForAsset=id=>(data.clips||[]).find(c=>c.asset===id&&(c.kind==='video'||c.kind==='audio'));
  const wordsForAsset=a=>{
   if(Array.isArray(opts.words)&&opts.words.length)return opts.words;
   const c=clipForAsset(a.id);
   const w=extractCaptionWords(data,c);
   return w.length?w:undefined;
  };
  const req={preset,options:{}};

  if(preset==='multicam'){
   const cams=(opts.cameras?.length?opts.cameras:eligible.filter(a=>a.kind==='video').map((a,i)=>({
    assetId:a.id,
    id:'Cam '+(i+1),
    speakers:opts.cameraSpeakers?.[a.id]||[],
    wide:!!opts.cameraWide?.[a.id],
    offset_seconds:Number.isFinite(opts.cameraOffsets?.[a.id])?Number(opts.cameraOffsets[a.id]):undefined,
   }))).filter(c=>assetMap.has(c.assetId));
   if(!cams.length)throw Error('Add at least one video camera clip for multicam.');
   req.cameras=cams.map((c,i)=>{
    const media=stripAssetPath(assetMap.get(c.assetId));
    if(!media||!media.grant)throw Error('Camera clip must be linked in this movie.');
    const entry={media,id:String(c.id||'Cam '+(i+1)).slice(0,40)};
    if(Array.isArray(c.speakers)&&c.speakers.length)entry.speakers=c.speakers.map(s=>String(s).trim()).filter(Boolean);
    if(c.wide)entry.wide=true;
    if(Number.isFinite(c.offset_seconds))entry.offset_seconds=c.offset_seconds;
    return entry;
   });
   const audioAsset=opts.audioAssetId?assetMap.get(opts.audioAssetId):assetMap.get(cams[0].assetId);
   if(audioAsset?.grant&&(audioAsset.kind==='audio'||audioAsset.audio?.length)){
    req.audio_media=stripAssetPath(audioAsset);
   }
   if(opts.syncJobId)req.sync_job_id=String(opts.syncJobId);
   if(opts.speakersJobId)req.speakers_job_id=String(opts.speakersJobId);
   if(opts.turns?.length)req.turns=opts.turns;
   else if(String(opts.turnsText||'').trim())req.turns=parseTurnsText(opts.turnsText);
   req.options.pace=['normal','calm','fast'].includes(opts.pace)?opts.pace:'normal';
   if(Number.isFinite(opts.minHold)&&opts.minHold>=0.2&&opts.minHold<=30)req.options.min_hold=Number(opts.minHold);
   req.options.reactions=opts.reactions!==false;
   return req;
  }

  if(preset==='social'){
   const recAsset=assetMap.get(opts.recordingAssetId)||eligible[0];
   const media=stripAssetPath(recAsset);
   if(!media||!media.grant)throw Error('Choose one linked recording for short versions.');
   const w=wordsForAsset(recAsset);
   req.recording={media,id:String(recAsset.name||'Take 1').slice(0,40)};
   if(w)req.recording.words=w;
   const targets=Array.isArray(opts.targets)&&opts.targets.length?opts.targets.map(Number).filter(n=>n>=3&&n<=600):[15,30];
   req.options.targets=targets.length?targets:[15,30];
   req.options.shapes=Array.isArray(opts.shapes)&&opts.shapes.length?opts.shapes:['horizontal','vertical'];
   req.options.hook=['auto','opening','teaser'].includes(opts.hook)?opts.hook:'auto';
   req.options.tighten=opts.tighten!==false;
   req.options.count=Math.max(1,Math.min(5,Math.round(Number(opts.count)||1)));
   return req;
  }

  req.takes=eligible.slice(0,32).map((a,i)=>{
   const media=stripAssetPath(a);
   if(!media||!media.grant)throw Error('Every take must be linked in this movie.');
   const take={media,id:String(a.name||'Take '+(i+1)).slice(0,40)};
   const w=wordsForAsset(a);
   if(w)take.words=w;
   return take;
  });

  if(preset==='script-assembly'){
   const beats=Array.isArray(opts.beats)?opts.beats:parseScriptBeats(opts.scriptText);
   if(!beats.length)throw Error('Enter at least one script line to match.');
   req.beats=beats;
   req.options.prefer=['best','last','first'].includes(opts.prefer)?opts.prefer:'best';
   req.options.gaps=opts.gaps!==false;
   req.options.whole_sentences=opts.wholeSentences!==false;
  }else if(preset==='selects'){
   const brief=String(opts.brief||'').trim();
   if(!brief)throw Error('Enter words or phrases to pull selects for.');
   req.options.brief=brief;
   req.options.seconds=Math.max(5,Math.min(3600,Number(opts.seconds)||60));
   req.options.order=opts.order==='best'?'best':'source';
   if(opts.beatsJobId)req.beats_job_id=String(opts.beatsJobId);
  }else if(preset==='highlights'){
   const minS=Math.max(1,Math.min(600,Number(opts.minSeconds)||6));
   const maxS=Math.max(minS+1,Math.min(1800,Number(opts.maxSeconds)||60));
   req.options.min_seconds=minS;
   req.options.max_seconds=maxS;
   req.options.count=Math.max(1,Math.min(50,Math.round(Number(opts.count)||5)));
  }
  return req;
 }

 function buildMovieFromAssembly(sourceMovie,assembly,opts={}){
  if(!sourceMovie||!Array.isArray(sourceMovie.assets))throw Error('Open a movie first.');
  const tl=assembly?.timeline;
  if(!tl||!Array.isArray(tl.clips)||!tl.clips.length)throw Error('This assembly has no clips to open.');
  const rate=rateLabelFromFps(tl.fps||sourceMovie.rate);
  const fps=rateNum(rate)||30;
  const width=Array.isArray(opts.size)&&opts.size.length===2?Math.round(opts.size[0]):sourceMovie.width||1920;
  const height=Array.isArray(opts.size)&&opts.size.length===2?Math.round(opts.size[1]):sourceMovie.height||1080;
  const even=n=>Math.max(16,Math.min(8192,Math.round(n/2)*2));
  const title=String(opts.title||((sourceMovie.title||'Movie')+' · Assembly')).replace(/[\u0000-\u001f\u007f]/g,'').slice(0,100);

  const srcAssets=new Map(sourceMovie.assets.filter(a=>a&&a.id).map(a=>[a.id,a]));
  const usedAssets=new Map();
  const v1={id:uid('tr'),name:'Picture',role:'picture',mute:false,hidden:false,locked:false,solo:false,gain:0,pan:0};
  const a1={id:uid('tr'),name:'Dialogue',role:'dialogue',mute:false,hidden:false,locked:false,solo:false,gain:0,pan:0};
  const clips=[];
  let needsAudio=false;

  for(const raw of tl.clips){
   const asset=srcAssets.get(raw.asset_id);
   if(!asset)continue;
   const trackKind=raw.track==='A1'?'audio':'video';
   if(trackKind==='audio'&&asset.kind!=='audio'&&!(asset.audio?.length))continue;
   if(trackKind==='video'&&asset.kind!=='video'&&asset.kind!=='image')continue;
   if(!usedAssets.has(asset.id)){
    usedAssets.set(asset.id,JSON.parse(JSON.stringify(asset)));
   }
   const at=Math.max(0,Math.round(Number(raw.at_frame)||0));
   const speed=Number.isFinite(raw.speed)&&raw.speed>=0.1&&raw.speed<=8?Number(raw.speed):1;
   const src=Math.max(0,Number(raw.in)||0);
   let n=Math.max(1,Math.round(Number(raw.frames)||Math.max(1,Math.round((Number(raw.duration)||1)*fps))));
   if(trackKind!=='image'&&!asset.offline&&Number.isFinite(asset.duration)){
    if(src>=asset.duration)continue;
    const maxFrames=Math.floor(((asset.duration+0.04)-src)*fps/speed);
    if(maxFrames<1)continue;
    if(n>maxFrames)n=maxFrames;
   }
   const cid=uid('cl');
   if(trackKind==='audio'){
    needsAudio=true;
    clips.push({id:cid,track:a1.id,asset:asset.id,kind:'audio',name:raw.camera||raw.take||asset.name||'Sound',at,n,src,x:0,y:0,w:even(width),h:even(height),fit:'contain',speed,audioTrack:0,gain:0,pan:0});
   }else{
    clips.push({id:cid,track:v1.id,asset:asset.id,kind:asset.kind,name:raw.camera||raw.take||asset.name||'Shot',at,n,src,x:0,y:0,w:even(width),h:even(height),fit:'contain',speed,audioTrack:0});
   }
  }
  if(!clips.length)throw Error('None of the assembled clips match media in this movie.');
  const tracks=needsAudio?[v1,a1]:[v1];
  const markers=(Array.isArray(tl.gaps)?tl.gaps:[]).slice(0,200).map(g=>({
   id:uid('mk'),
   at:Math.max(0,Math.round(Number(g.at_frame)||0)),
   name:String(g.reason||'Gap').slice(0,80),
  }));
  return {
   format:'producer.movie/1',
   title,
   width:even(width),
   height:even(height),
   rate,
   background:'#000000',
   assets:[...usedAssets.values()],
   tracks,
   clips,
   markers,
   duck:false,
   limiter:true,
   master:0,
  };
 }

 const model={
  PRESETS,
  extractCaptionWords,
  parseScriptBeats,
  parseTurnsText,
  buildAssembleRequest,
  buildMovieFromAssembly,
 };

 let T=null,ui=null,session=null;
 const task=(b,key)=>{b.dataset.task=key;return b;};
 function install(shared,bridge){T=shared;ui=bridge;}

 function badge(kind,text){return ui.el('span','assemble-badge '+(kind||''),text);}

 function open(initialPreset='script-assembly'){
  if(!T||!ui)return;
  T.alone();
  const wrap=ui.body();wrap.classList.add('tool-sheet','assemble-sheet');
  const startPreset=PRESETS.some(([k])=>k===initialPreset)?initialPreset:'script-assembly';
  const assets=ui.data()?.assets||[];
  const vids=assets.filter(a=>a&&!a.offline&&a.grant&&a.kind==='video');
  const camSpeakers={};
  vids.forEach((v,i)=>{camSpeakers[v.id]=i===0?'Speaker A':i===1?'Speaker B':'';});

  const s={
   wrap,
   preset:startPreset,
   scriptText:'',
   prefer:'best',
   gaps:true,
   brief:'',
   selectSeconds:60,
   order:'source',
   pace:'normal',
   minHold:1.5,
   reactions:true,
   turnsText:'',
   camSpeakers,
   camWide:{},
   minSeconds:6,
   maxSeconds:60,
   count:5,
   targets:'15, 30',
   shapes:new Set(['horizontal','vertical']),
   hook:'auto',
   tighten:true,
   busy:false,
   err:'',
   res:null,
   drawn:'',
  };
  session=s;
  const cleanup=()=>{if(session===s)session=null;};

  const stopActive=async()=>{try{await T.ask('assemble-stop',{},T.who());}catch(_){}};

  const runAssembly=async()=>{
   const data=ui.data();
   const curVids=(data?.assets||[]).filter(a=>a&&!a.offline&&a.grant&&a.kind==='video');
   let req;
   try{
    const camList=curVids.map((v,i)=>({
     assetId:v.id,
     id:'Cam '+(i+1),
     speakers:String(s.camSpeakers[v.id]||'').split(',').map(x=>x.trim()).filter(Boolean),
     wide:!!s.camWide[v.id],
    }));
    const targets=s.targets.split(/[,\s]+/).map(Number).filter(n=>Number.isFinite(n)&&n>=3&&n<=600);
    req=buildAssembleRequest(s.preset,data,{
     scriptText:s.scriptText,
     prefer:s.prefer,
     gaps:s.gaps,
     brief:s.brief,
     seconds:s.selectSeconds,
     order:s.order,
     cameras:camList,
     pace:s.pace,
     minHold:s.minHold,
     reactions:s.reactions,
     turnsText:s.turnsText,
     minSeconds:s.minSeconds,
     maxSeconds:s.maxSeconds,
     count:s.count,
     targets,
     shapes:[...s.shapes],
     hook:s.hook,
     tighten:s.tighten,
    });
   }catch(e){s.err=String(e.message||e);draw();return;}
   s.busy=true;s.err='';s.res=null;draw();
   try{
    const res=await T.ask('assemble-run',req,T.who());
    if(session!==s)return;
    s.res=res;
    const label=PRESETS.find(([k])=>k===s.preset)?.[1]||'Assembly';
    toast(label+' ready — review before keeping');
   }catch(e){
    if(session===s)s.err=String(e.message||e);
   }finally{
    if(session===s){s.busy=false;draw();}
   }
  };

  const openAsNew=async(payload,opts={})=>{
   try{
    const movie=buildMovieFromAssembly(ui.data(),payload,opts);
    await ui.openAssembledMovie(movie);
    toast('Opened as a new edit tab');
   }catch(e){
    s.err=String(e.message||e);draw();
   }
  };

  const draw=()=>{
   if(!wrap.isConnected){cleanup();return;}
   const curVids=(ui.data()?.assets||[]).filter(a=>a&&!a.offline&&a.grant&&a.kind==='video');
   const sig=JSON.stringify([
    s.preset,s.prefer,s.gaps,s.order,s.pace,s.reactions,s.hook,s.tighten,[...s.shapes],
    s.busy,s.err,s.res?.preset,s.res?.timeline?.frames,s.res?.versions?.length,curVids.length,
   ]);
   if(s.drawn===sig)return;
   const held=wrap.contains(document.activeElement)?document.activeElement:null;
   const key=held?.dataset.task,first=!s.drawn;
   s.drawn=sig;wrap.replaceChildren();

   const modes=ui.el('div','movie-segments assemble-modes');
   PRESETS.forEach(([k,label])=>{
    const b=task(ui.btn(label+' assembly',null,()=>{s.preset=k;s.err='';s.res=null;draw();},label),'assemble-tab-'+k);
    ui.attr(b,'aria-pressed',s.preset===k);
    modes.append(b);
   });
   wrap.append(modes);

   if(s.busy){
    const busyBox=ui.el('div','assemble-busy');
    const lbl=ui.el('span','','Building rough assembly…');ui.attr(lbl,'role','status');
    busyBox.append(lbl,task(ui.btn('Cancel assembly','close',stopActive,'Cancel','assemble-chip'),'assemble-stop'));
    wrap.append(busyBox);
   }
   if(s.err){
    const p=ui.el('p','tool-line strong assemble-err',s.err);ui.attr(p,'role','status');
    wrap.append(p);
   }

   const form=ui.el('div','assemble-card');
   if(s.preset==='script-assembly'){
    form.append(ui.el('strong','','Script to timeline'));
    const ta=task(ui.el('textarea'),'assemble-script-input');
    ta.rows=4;
    ta.placeholder='One beat per line:\nHello everyone welcome to the studio.\nSHOT: Wide shot of the desk';
    ta.value=s.scriptText;ta.oninput=()=>{s.scriptText=ta.value;};
    form.append(ta);
    form.append(ui.field('Take preference',task(ui.choice('Take preference',[['best','Best match'],['last','Last take'],['first','First take']],s.prefer,v=>{s.prefer=v;draw();}),'assemble-prefer')));
    const gLbl=ui.el('label','tool-place'),gCb=task(ui.el('input'),'assemble-gaps');
    gCb.type='checkbox';gCb.checked=s.gaps;gCb.onchange=()=>{s.gaps=gCb.checked;draw();};
    gLbl.append(gCb,ui.el('span','','Leave gaps for missing lines'));
    form.append(gLbl);
   }else if(s.preset==='selects'){
    form.append(ui.el('strong','','Pull selects by brief'));
    const inp=task(ui.el('input'),'assemble-brief-input');
    inp.placeholder='e.g. "welcome" camera lighting';
    inp.value=s.brief;inp.oninput=()=>{s.brief=inp.value;};
    form.append(ui.field('Keywords',inp));
    const sec=task(ui.el('input'),'assemble-select-seconds');
    sec.type='number';sec.min='5';sec.max='3600';sec.value=String(s.selectSeconds);
    sec.oninput=()=>{s.selectSeconds=Number(sec.value)||60;};
    form.append(ui.field('Length (s)',sec));
    form.append(ui.field('Order',task(ui.choice('Selects order',[['source','Source order'],['best','Best first']],s.order,v=>{s.order=v;draw();}),'assemble-order')));
   }else if(s.preset==='multicam'){
    form.append(ui.el('strong','','Speaker-switched multicam'));
    if(!curVids.length){
     form.append(ui.el('p','muted small','Add two or more video clips to switch between cameras.'));
    }else{
     curVids.slice(0,6).forEach((v,i)=>{
      const row=ui.el('div','assemble-cam-row');
      row.append(ui.el('span','assemble-cam-name','Cam '+(i+1)));
      const sp=task(ui.el('input'),'assemble-cam-speaker-'+i);
      sp.placeholder='Speaker';
      sp.value=s.camSpeakers[v.id]||'';
      sp.oninput=()=>{s.camSpeakers[v.id]=sp.value;};
      row.append(sp);
      const wb=ui.btn('Wide angle',null,()=>{s.camWide[v.id]=!s.camWide[v.id];draw();},'Wide','assemble-chip'+(s.camWide[v.id]?' active':''));
      row.append(wb);
      form.append(row);
     });
    }
    const ta=task(ui.el('textarea'),'assemble-turns-input');
    ta.rows=3;
    ta.placeholder='Optional speaker turns:\nSpeaker A: 0.0-4.0\nSpeaker B: 4.0-8.0';
    ta.value=s.turnsText;ta.oninput=()=>{s.turnsText=ta.value;};
    form.append(ta);
    form.append(ui.field('Pace',task(ui.choice('Cut pace',[['normal','Normal'],['calm','Calm'],['fast','Fast']],s.pace,v=>{s.pace=v;draw();}),'assemble-pace')));
    const hold=task(ui.el('input'),'assemble-min-hold');
    hold.type='number';hold.step='0.5';hold.min='0.2';hold.max='30';hold.value=String(s.minHold);
    hold.oninput=()=>{s.minHold=Number(hold.value)||1.5;};
    form.append(ui.field('Min hold (s)',hold));
   }else if(s.preset==='highlights'){
    form.append(ui.el('strong','','Candidate highlights'));
    const mn=task(ui.el('input'),'assemble-min-sec');mn.type='number';mn.min='1';mn.value=String(s.minSeconds);mn.oninput=()=>{s.minSeconds=Number(mn.value)||6;};
    const mx=task(ui.el('input'),'assemble-max-sec');mx.type='number';mx.min='2';mx.value=String(s.maxSeconds);mx.oninput=()=>{s.maxSeconds=Number(mx.value)||60;};
    const ct=task(ui.el('input'),'assemble-count');ct.type='number';ct.min='1';ct.max='50';ct.value=String(s.count);ct.oninput=()=>{s.count=Number(ct.value)||5;};
    form.append(ui.field('Min length (s)',mn),ui.field('Max length (s)',mx),ui.field('Max count',ct));
   }else{
    form.append(ui.el('strong','','Short social versions'));
    const tg=task(ui.el('input'),'assemble-targets');tg.value=s.targets;tg.placeholder='15, 30, 60';tg.oninput=()=>{s.targets=tg.value;};
    form.append(ui.field('Targets (s)',tg));
    const chips=ui.el('div','assemble-chips');
    [['horizontal','16:9'],['vertical','9:16'],['square','1:1']].forEach(([k,lbl])=>{
     const on=s.shapes.has(k);
     const b=ui.btn(lbl,null,()=>{if(s.shapes.has(k)){if(s.shapes.size>1)s.shapes.delete(k);}else s.shapes.add(k);draw();},lbl,'assemble-chip'+(on?' active':''));
     ui.attr(b,'aria-pressed',on);chips.append(b);
    });
    form.append(chips);
    form.append(ui.field('Hook',task(ui.choice('Hook mode',[['auto','Auto'],['opening','Opening'],['teaser','Teaser']],s.hook,v=>{s.hook=v;draw();}),'assemble-hook')));
   }

   const go=task(ui.btn('Build rough assembly','cuts',runAssembly,s.busy?'Building…':'Build rough cut','commit'),'assemble-run');
   go.disabled=s.busy;
   form.append(ui.row(go));
   wrap.append(form);

   if(s.res){
    const r=s.res;
    const sum=ui.el('div','assemble-card');
    const head=ui.el('div','assemble-card-head');
    if(r.preset==='social'){
     const nVer=r.versions?.length||0;
     head.append(ui.el('strong','',nVer+' short version'+(nVer===1?'':'s')),badge(nVer?'ok':'amber','Review'));
     sum.append(head);
     (r.versions||[]).slice(0,8).forEach((v,vi)=>{
      const vCard=ui.el('div','assemble-item');
      const vTop=ui.el('div','assemble-card-head');
      vTop.append(ui.el('strong','',Math.round(v.target||0)+'s cut · '+clock(v.seconds)),badge('','Score '+(Number(v.score)||0).toFixed(2)));
      vCard.append(vTop);
      if(v.reason)vCard.append(ui.el('p','muted small assemble-note',v.reason));
      const btns=ui.el('div','assemble-chips');
      (v.shapes?.length?v.shapes:[{shape:'horizontal',size:[1920,1080]}]).forEach(sh=>{
       const openBtn=task(ui.btn('Open '+sh.shape,'film',()=>openAsNew(v,{title:'Short '+Math.round(v.target||0)+'s ('+sh.shape+')',size:sh.size}),'Open '+sh.shape,'assemble-chip'),'assemble-open-ver-'+vi+'-'+sh.shape);
       btns.append(openBtn);
      });
      vCard.append(btns);
      sum.append(vCard);
     });
    }else{
     const nClips=r.timeline?.clips?.length||0;
     head.append(ui.el('strong','',nClips+' clip'+(nClips===1?'':'s')+' · '+clock(r.timeline?.duration)),badge(nClips?'ok':'amber','Non-destructive'));
     sum.append(head);
     const metrics=ui.el('div','assemble-metrics');
     const pairs=[];
     if(r.counts?.covered!=null)pairs.push(['Covered',r.counts.covered+'/'+r.counts.lines]);
     if(r.counts?.missing!=null)pairs.push(['Missing',r.counts.missing]);
     if(r.counts?.selected!=null)pairs.push(['Selected',r.counts.selected]);
     if(r.counts?.shots!=null)pairs.push(['Shots',r.counts.shots]);
     if(r.counts?.reactions!=null)pairs.push(['Reactions',r.counts.reactions]);
     if(r.counts?.found!=null)pairs.push(['Found',r.counts.found]);
     pairs.forEach(([k,v])=>{
      const m=ui.el('div','assemble-metric');m.append(ui.el('small','',k),ui.el('strong','',String(v)));metrics.append(m);
     });
     if(pairs.length)sum.append(metrics);
     if(nClips){
      const openBtn=task(ui.btn('Open as new edit','film',()=>openAsNew(r,{title:(PRESETS.find(([k])=>k===r.preset)?.[1]||'Assembly')+' cut'}),'Open as new edit','commit'),'assemble-open-new');
      sum.append(ui.row(openBtn));
     }
     const items=(r.timeline?.clips||[]).filter(c=>c.track!=='A1').slice(0,12);
     if(items.length){
      const list=ui.el('div','assemble-list');
      items.forEach(c=>{
       const row=ui.el('div','assemble-item');
       const top=ui.el('div','assemble-card-head');
       top.append(ui.el('strong','',c.camera||c.take||c.source_name||c.id||'Clip'),badge('',clock(c.at)));
       row.append(top);
       if(c.reason)row.append(ui.el('p','muted small assemble-note',c.reason));
       list.append(row);
      });
      sum.append(list);
     }
    }
    if(r.warnings?.length||r.limits){
     const more=ui.el('details','tool-more');more.append(ui.el('summary','','Notes & limits'+(r.warnings?.length?' ('+r.warnings.length+')':'')));
     (r.warnings||[]).slice(0,12).forEach(w=>more.append(ui.el('p','muted small assemble-note',w)));
     if(r.limits)more.append(ui.el('p','muted small assemble-note',r.limits));
     sum.append(more);
    }
    wrap.append(sum);
   }

   if(held)((key&&wrap.querySelector('[data-task="'+key+'"]'))||wrap.querySelector('button:not([hidden]):not(:disabled)'))?.focus({preventScroll:true});
   else if(first)wrap.parentElement.scrollTop=0;
  };

  s.draw=draw;
  ui.panel('assemble-assist','Rough assembly',wrap,cleanup);
  draw();
 }

 const draw=()=>{session?.draw?.();};
 const edited=()=>{session?.draw?.();};
 const reset=()=>{session=null;};
 const keys=()=>false;

 return {install,open,draw,edited,reset,keys,model};
})();
if(typeof module!=='undefined'&&module.exports)module.exports=assembleAssist;
