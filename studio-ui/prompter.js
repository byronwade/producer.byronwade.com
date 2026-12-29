'use strict';
// The teleprompter: its switch at the foot of the sidebar, and its page.
// The reading stage is Cue, served by Producer for this and every other screen.
// Its frame is never moved or rebuilt while it is on: someone may be reading.
const prompterDesk=(()=>{
 let status={on:false},timer=0,busy=false,shown=false,place='network',code='',ending=0,leaving=0,warned='',ready=null,empty=null,asked=0;
 let desk,part;
 const seconds=n=>Number(n.toFixed(1))+(n===1?' second':' seconds');

 async function ask(action,args={}){
  take(await api('prompter',{action,...args}));
 }
 function take(next){
  status=next;
  drawSwitch();
  draw();
  clearTimeout(timer);
  if(!status.on)return;
  const wait=status.internet.state==='starting'?1000:shown&&!document.hidden?2500:8000;
  timer=setTimeout(look,wait);
 }
 async function look(){
  if(busy)return;
  try{await ask('status');}
  catch{clearTimeout(timer);timer=setTimeout(look,8000);}
 }
 // The page in the frame keeps the scripts. It answers when all of them are saved.
 const frameOf=()=>part?.stage.firstElementChild;
 const origin=()=>new URL(status.studio).origin;
 addEventListener('message',e=>{
  const frame=frameOf();
  if(status.on&&frame&&e.source===frame.contentWindow&&e.origin===origin()){
   if(e.data?.cue==='ready')ready=frame;
   if(e.data?.cue==='empty')empty=frame;
  }
 });
 async function flush(){
  if(!status.on)return;
  // Other people's changes wait from this mark on. Everything before it gets saved.
  const {mark}=await api('prompter',{action:'hold'});
  try{
   await framed(mark);
   await api('prompter',{action:'keep'});
  }catch(error){
   await resume();
   throw error;
  }
 }
 // Closing may have turned it off already, so this also asks how things are.
 const resume=async()=>{if(status.on)await ask('release').catch(()=>{});};
 // Whether the page has scripts open. It says so itself, unless it is still loading.
 async function greet(frame){
  empty=null;
  for(let n=0;ready!==frame&&frame.dataset.loaded&&n<120;n++){
   if(empty===frame)return false;
   if(n%5===0)frame.contentWindow.postMessage({cue:'hello'},origin());
   await new Promise(done=>setTimeout(done,50));
  }
  if(ready!==frame&&frame.dataset.loaded)throw Error('The teleprompter page does not answer, so its latest changes may not be saved.');
  return ready===frame;
 }
 async function framed(mark){
  const frame=frameOf();
  if(!frame||!await greet(frame))return;
  const id=++asked;
  let draft=0;
  const saved=await new Promise(done=>{
   const hear=e=>{if(e.source===frame.contentWindow&&e.origin===origin()&&e.data?.cue==='saved'&&e.data.id===id){draft=e.data.draft;end(e.data.ok===true);}};
   const limit=setTimeout(()=>end(false),6000);
   function end(ok){clearTimeout(limit);removeEventListener('message',hear);done(ok);}
   addEventListener('message',hear);
   frame.contentWindow.postMessage({cue:'save',id,mark},origin());
  });
  const problems=[!saved&&'The latest changes to your teleprompter scripts are not saved.',draft&&'A teleprompter script you are writing is not saved yet. Save or discard it first.'].filter(Boolean);
  if(problems.length)throw Object.assign(Error(problems.join(' ')),{draft});
 }
 // Nothing is lost by surprise. Asking a second time goes ahead anyway, but not past something else.
 async function safely(){
  const known=leaving?warned:'',about=error=>error.message+(error.draft||'');
  clearTimeout(leaving);
  leaving=0;
  try{await flush();}
  catch(error){
   if(about(error)===known)return;
   warned=about(error);
   leaving=setTimeout(()=>{leaving=0;},10000);
   throw Error(error.message+' It is still on. Turn it off again to leave without saving.');
  }
 }
 async function turn(on){
  if(busy)return;
  busy=true;
  drawSwitch();
  try{
   if(!on)await safely();
   try{await ask(on?'start':'stop');}
   catch(error){await resume();await ask('status').catch(()=>{});throw error;}
   if(status.unsaved)toast('The teleprompter is off, but its last changes could not be saved. They are still here, and Producer tries again when it closes.',true);
   if(on)await harnessShell.setView('prompter');
  }finally{busy=false;drawSwitch();draw();}
 }
 async function during(b,run){
  if(b.disabled)return;
  b.disabled=true;
  try{await run();}finally{b.disabled=false;}
 }

 function toggle(id){
  const box=node('input','setting-toggle');
  box.type='checkbox';
  box.id=id;
  box.setAttribute('role','switch');
  box.setAttribute('aria-label','Teleprompter');
  box.onchange=guarded(async()=>{
   const on=box.checked;
   try{await turn(on);}finally{drawSwitch();}
  });
  return box;
 }
 function drawSwitch(){
  for(const id of ['prompterToggle','prompterPower']){
   const box=$(id);
   if(!box)continue;
   if(!busy)box.checked=status.on;
   box.disabled=busy;
  }
  const nav=$('navPrompter');
  if(!nav)return;
  const people=status.on?status.people.length:0;
  const label='Teleprompter'+(status.on?people?`, on, ${people} connected`:', on':', off');
  nav.dataset.on=status.on;
  nav.title=label;
  nav.setAttribute('aria-label',label);
  nav.querySelector('small').textContent=people||'';
 }

 function put(element,text){if(element.textContent!==text)element.textContent=text;}
 function build(){
  desk=node('section');
  desk.id='prompterDesk';
  desk.hidden=true;
  desk.setAttribute('aria-label','Teleprompter');
  $('harnessHub').after(desk);

  const head=node('header','pr-head'),title=node('div'),power=node('label','pr-power');
  part={note:node('p'),power:node('span','','Off')};
  title.append(node('h1','','Teleprompter'),part.note);
  power.append(part.power,toggle('prompterPower'));
  head.append(title,power);

  // Off: the page shows what it does, in words that light up as they are read.
  part.off=node('div','pr-off');
  const words=node('div','pr-words');
  words.setAttribute('aria-hidden','true');
  for(const line of ['Look up.','The words will find you.','Read at your own pace,','and tell them something','only you can say.'])words.append(node('span','',line));
  const about=node('div','pr-about'),start=button('Turn on','Turn on the teleprompter',guarded(()=>turn(true)));
  start.className='commit';
  about.append(node('h2','','Your script, on any screen'),
   node('p','','Open it on a phone, a tablet or the monitor by your camera. Every screen reads along, and people can change the words while you are live.'),start,
   node('p','pr-small','It opens on this PC only. You choose when to share it on your network or the internet.'));
  part.off.append(words,about);

  part.live=node('div','pr-live');
  part.stage=node('div','pr-stage');
  const share=node('aside','pr-share');
  share.setAttribute('aria-label','Share the teleprompter');

  const places=node('div','pr-places');
  places.setAttribute('role','group');
  places.setAttribute('aria-label','Where the screen is');
  part.places={};
  for(const [key,label] of [['network','This network'],['internet','Anywhere']]){
   const b=button(label,label,()=>{place=key;draw();},false);
   part.places[key]=b;
   places.append(b);
  }
  part.join=node('div','pr-join');
  part.square=node('div','pr-square');
  part.square.setAttribute('role','img');
  part.square.setAttribute('aria-label','Code that opens the script on a phone or tablet');
  part.says=node('p','pr-says');
  part.act=button('','',guarded(()=>during(part.act,async()=>{
   if(place==='internet')await ask('internet',{on:true});
   else await ask('start',{network:true});
  })));
  const copy=(who,name)=>guarded(async()=>{
   const link=status[who][place];
   if(!link)return;
   await navigator.clipboard.writeText(link);
   toast(name+' copied');
  });
  part.copyRead=button('Copy link','Copy the link for a reading screen',copy('reader','Reading link'));
  part.copyEdit=button('Copy editor link','Copy the link for people who may change the script',copy('editor','Editor link'));
  part.here=button('Open here','Open a reading screen on this PC',guarded(()=>api('prompter',{action:'open'})));
  part.buttons=node('div','pr-buttons');
  part.buttons.append(part.copyRead,part.here);
  part.close=button('','',guarded(()=>during(part.close,()=>place==='internet'?ask('internet',{on:false}):ask('start',{network:false}))));
  part.close.className='pr-quiet';
  part.join.append(part.square,part.says,part.act,part.buttons,part.close);

  const write=node('div','pr-row');
  const writeText=node('div');
  writeText.append(node('strong','','Write together'),node('small','','Editors can change the script and run it.'));
  write.append(writeText,part.copyEdit);

  const wait=node('label','pr-row'),waitText=node('div');
  part.delay=node('input');
  Object.assign(part.delay,{type:'number',min:0,max:120,step:.5,id:'prompterDelay'});
  part.delay.setAttribute('aria-label','Delay for reading screens, in seconds');
  part.delay.onchange=guarded(async()=>{
   const value=Math.min(120,Math.max(0,Number(part.delay.value)||0));
   part.delay.value=value;
   await ask('delay',{seconds:value});
   toast(value?'Reading screens follow '+seconds(value)+' later':'Reading screens follow without a delay');
  });
  waitText.append(node('strong','','Delay'),node('small','','To match a delayed stream.'));
  const unit=node('span','pr-unit');
  unit.append(part.delay,node('span','','s'));
  wait.append(waitText,unit);

  const crowd=node('div','pr-crowd');
  part.count=node('strong');
  part.people=node('ul');
  part.end=button('End all links','End all links',guarded(async()=>{
   if(!ending){
    ending=setTimeout(()=>{ending=0;draw();},5000);
    draw();
    return;
   }
   clearTimeout(ending);
   ending=0;
   await during(part.end,()=>ask('new_links'));
   toast('Everyone was disconnected. The links here are new.');
  }));
  part.end.className='pr-quiet';
  crowd.append(part.count,part.people,part.end);

  share.append(node('h2','','Add a screen'),places,part.join,write,wait,crowd);
  part.live.append(part.stage,share);
  desk.append(head,part.off,part.live);
 }

 async function drawCode(link){
  if(code===link)return;
  code=link;
  part.square.replaceChildren();
  if(!link)return;
  const {width,cells}=await api('prompter',{action:'qr',who:'reader',place});
  if(code!==link)return;
  const svg=document.createElementNS('http://www.w3.org/2000/svg','svg'),path=document.createElementNS(svg.namespaceURI,'path');
  svg.setAttribute('viewBox',`-2 -2 ${width+4} ${width+4}`);
  svg.setAttribute('shape-rendering','crispEdges');
  let d='';
  for(let y=0;y<width;y++)for(let x=0;x<width;x++){
   if(cells[y*width+x]!=='1')continue;
   const from=x;
   while(x+1<width&&cells[y*width+x+1]==='1')x++;
   d+=`M${from} ${y}h${x-from+1}v1H${from}z`;
  }
  path.setAttribute('d',d);
  svg.append(path);
  part.square.replaceChildren(svg);
 }

 function draw(){
  if(!desk)return;
  const on=status.on;
  put(part.power,busy&&!on?'Starting…':on?'On':'Off');
  put(part.note,on?status.title||'Choose or write a script':'A script that every screen can read, wherever it is.');
  part.off.hidden=on;
  part.live.hidden=!on;
  const frame=part.stage.firstElementChild;
  if(!on){
   if(frame)frame.remove();
   code='';
   part.square.replaceChildren();
   return;
  }
  // The frame starts when the page is first opened. After that it stays, also behind other pages.
  if((shown||frame)&&frame?.dataset.link!==status.studio){
   const next=node('iframe');
   next.title='Teleprompter script and controls';
   next.allow='microphone; fullscreen; screen-wake-lock; clipboard-write';
   next.dataset.link=status.studio;
   next.onload=()=>{next.dataset.loaded='yes';};
   next.src=status.studio;
   part.stage.replaceChildren(next);
  }
  for(const [key,b] of Object.entries(part.places))b.setAttribute('aria-pressed',String(key===place));
  const link=status.reader[place],{state:net,problem,installed}=status.internet;
  const web=place==='internet';
  let says='',act='';
  if(link)says=web?'Anyone with this link can read the script, on any connection.':'Scan with a phone or tablet on this network.';
  else if(!web){
   says=status.network?'This PC has no network address right now. Connect it, or use Anywhere.':'Only this PC can open the teleprompter. Share it to add phones and tablets on this network. Windows may ask you to allow that.';
   if(!status.network)act='Share on this network';
  }else if(net==='starting')says='Opening a link. This takes a few seconds.';
  else if(!installed)says='Links that work anywhere need the free cloudflared program from Cloudflare. Install it, then open this page again.';
  else{
   says=problem||'Make a temporary link through Cloudflare, for screens that are not on this network. It ends when you close it.';
   act=problem?'Try again':'Make a link';
  }
  put(part.says,says);
  part.says.classList.toggle('pr-problem',!!problem&&web&&!link);
  put(part.act,act);
  part.act.setAttribute('aria-label',act);
  part.act.hidden=!act;
  part.square.hidden=!link;
  part.copyRead.hidden=!link;
  const close=web?'Close internet link':'Stop sharing on this network';
  put(part.close,close);
  part.close.setAttribute('aria-label',close);
  part.close.hidden=web?!['starting','on'].includes(net):!status.network;
  part.copyEdit.disabled=!status.editor[place];
  part.copyEdit.title=status.editor[place]?'Copy the link for people who may change the script':web?'Make a link first':'Share on this network first';
  part.join.dataset.state=link?'ready':net==='starting'&&web?'busy':'none';
  if(shown)drawCode(link||'').catch(()=>{code='';});
  if(document.activeElement!==part.delay)part.delay.value=status.delay;
  const people=status.people;
  put(part.count,people.length?people.length===1?'1 connected':people.length+' connected':'No other screens yet');
  const rows=people.map(p=>p.name||(p.role==='editor'?'Guest editor':'Reading screen'));
  if(part.people.dataset.rows!==rows.join('\n')){
   part.people.dataset.rows=rows.join('\n');
   part.people.replaceChildren(...rows.map((name,i)=>{const row=node('li','',name);row.dataset.role=people[i].role;return row;}));
  }
  put(part.end,ending?'End them now':'End all links');
 }

 /** Called by the shell whenever the page in front changes. */
 function sync(view){
  if(!desk)return;
  const now=view==='prompter';
  desk.hidden=!now;
  if(now===shown)return;
  shown=now;
  if(shown){draw();look();}
 }
 function install(nav){
  build();
  const row=node('div','side-prompter');
  row.id='sidePrompter';
  nav.id='navPrompter';
  nav.type='button';
  nav.append(node('span','','Teleprompter'),node('small'));
  row.append(nav,toggle('prompterToggle'));
  $('side').querySelector('.side-foot').before(row);
  drawSwitch();
  document.addEventListener('visibilitychange',()=>{if(!document.hidden&&status.on)look();});
  look();
 }
 return {install,sync,turn,flush,resume,isOn:()=>status.on};
})();
