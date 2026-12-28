'use strict';
// Rendering and history are deliberately separate from the executor. Tool payloads
// (including device IDs, scene collections and chat content) never enter the thread.
const chatUI=(()=>{
 const icons={
  copy:'M9 9h11v12H9zM5 16H3V3h12v2',quote:'M10 6H5v7h5c0 3-2 4-4 5m14-12h-5v7h5c0 3-2 4-4 5',
  reuse:'M4 10V4m0 6h6M4 10a8 8 0 1 1 2 8',check:'M5 12l4 4L19 6',
  eye:'M2 12Q12-3 22 12Q12 27 2 12M9 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0',
  back:'M9 5 3 11l6 6M4 11h11a6 6 0 0 1 6 6v2',redo:'M15 5l6 6-6 6m5-6H9a6 6 0 0 0-6 6v2',
  add:'M12 6H5v13h13v-6m-9 2 1-4 9-9 3 3-9 9z',layer:'M3 8l9-5 9 5-9 5zM3 13l9 5 9-5M3 17.5l9 5 9-5',
  thread:'M4 5h16v11H9l-5 4zM8 9h8m-8 3h5', context:'M10 8a4 4 0 1 0 6 3.5V8m0 4q0 4 3 3t2-5A9 9 0 1 0 17 20',
  more:'M12 5h.05M12 12h.05M12 19h.05',move:'M5 5h4M5 5v4m10-4h4v4M5 15v4h4m6 0h4v-4M9 12h6m-3-3v6',
  warn:'M12 8v5m0 3v.3M3 12a9 9 0 1 1 18 0 9 9 0 1 1-18 0',
  edit:'M4 16l11-11 4 4L8 20H4zM13 7l4 4',
  branch:'M6 4v12m0 0a2.5 2.5 0 1 0 0 5 2.5 2.5 0 1 0 0-5zm0 0c0-6 11-1 11-9m0 0a2.5 2.5 0 1 0 0-5 2.5 2.5 0 1 0 0 5z',
  bookmark:'M6 4a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v17l-6-4-6 4z'
 };
 const icon=key=>deskGlyph(icons[key]||key);
 const label=s=>String(s||'').replace(/[\r\n\t]/g,' ').trim().slice(0,92);
 const engine=type=>type==='Studio local tools'?'Local':type;
 const id=()=>crypto.randomUUID();
 function action(key,title,fn,cl='',text=''){
  const el=button('',title,fn);el.title=title;el.className=cl;
  el.append(icon(key));if(text)el.append(document.createTextNode(text));return el;
 }
 function copyButton(text,title,cl){
  let reset;
  const copy=action('copy',title,async()=>{
   try{await navigator.clipboard.writeText(text);}
   catch{return toast('Couldn’t copy. Select the text and copy it manually.');}
   clearTimeout(reset);copy.replaceChildren(icon('check'));copy.title='Copied';
   copy.setAttribute('aria-label','Copied');
   reset=setTimeout(()=>{
    copy.replaceChildren(icon('copy'));copy.title=title;copy.setAttribute('aria-label',title);
   },1500);
  },cl);
  return copy;
 }
 function draft(text,quoted=false){
  const field=$('chatPrompt');
  field.value+=(field.value?quoted?'\n\n':'\n':'')+text;
  field.dispatchEvent(new Event('input'));field.focus();
  field.setSelectionRange(field.value.length,field.value.length);field.scrollTop=field.scrollHeight;
 }
 function quoteButton(body,text){
  const selection=()=>{
   const s=getSelection();
   return s&&!s.isCollapsed&&body.contains(s.anchorNode)&&body.contains(s.focusNode)?s.toString().trim():'';
  };
  const quote=action('quote','Quote this response in the draft',()=>{
   const words=selection()||String(text);
   draft(words.split('\n').map(line=>'> '+line).join('\n')+'\n\n',true);
  },'quote-response');
  // A press must not collapse the selection before the click reads it.
  quote.onpointerdown=e=>{if(selection())e.preventDefault();};
  quote.onpointerenter=()=>{quote.title=selection()?'Quote selection in the draft':'Quote this response in the draft';};
  return quote;
 }
 function message(role,text,context,meta={},key=id(),saved=false){
  const m=messageRow(role,text,context,meta,key,saved);
  append(m);if(role==='user'||activeChat.follow)jumpToLatest();
  return m;
 }
 function messageRow(role,text,context,meta={},key=id(),saved=false){
  const user=role==='user',m=node('div','chat-message '+role);
  m._entry={role,text,context,meta,key,saved};
  if(meta.say){m.setAttribute('aria-live','off');m.append(node('small','sr-only','Producer'),says.row(meta.say));return m;}
  const head=node('small','sr-only',(user?'You':'Producer')+(context?' · '+engine(context):''));
  m.append(head,user?node('div','question-body',text):formatReply(text));
  const actions=node('div',user?'prompt-actions message-actions':'reply-actions message-actions');
  actions.setAttribute('role','group');actions.setAttribute('aria-label',user?'Message actions':'Response actions');
  const bookmark=action('bookmark','Bookmark message',()=>act('bookmark',key),'bookmark-message');
  bookmark.setAttribute('aria-pressed',String(saved));
  bookmark.title=saved?'Remove bookmark':'Bookmark message';
  m.append(actions);
  if(user){
   if(context)m.title='Asked about '+context;
   actions.append(copyButton(text,'Copy prompt','copy-prompt'),
    action('reuse','Reuse this prompt',()=>draft(text),'reuse-prompt'),
    action('edit','Edit in a new chat',()=>act('branch',key),'edit-prompt'),bookmark);
  }else{
   actions.append(copyButton(text,'Copy response','copy-response'),
    quoteButton(m.querySelector('.reply-body'),text),
    action('branch','Branch from this response',()=>act('branch',key),'branch-response'),bookmark);
   if(meta.target)actions.append(action('eye','Reveal '+meta.target.name,()=>act('reveal',meta.target),'show-change','Show'));
   if(meta.record){
    const revert=action(meta.undone?'redo':'back',meta.undone?'Redo change':'Undo change',()=>act('undo',meta.record),'revert-change',meta.undone?'Redo':'Undo');
    revert.dataset.record=meta.record;actions.append(revert);
   }
   if(context)actions.append(node('span','engine-label',engine(context)));
   if(meta.options?.length){
    const options=node('div','answer-options');
    for(const {title,value,swatch} of meta.options.slice(0,6)){
     const choice=button(title,title,()=>sendChat(value||title));
     if(/^#[0-9a-f]{6}$/i.test(swatch||''))choice.style.setProperty('--choice',swatch);
     options.append(choice);
    }
    m.append(options);
   }
  }
  return m;
 }
 // The main window owns session state. Only a key travels back from a detached
 // window, so a delayed click can never apply to a different chat or message.
 function findRow(key){
  return [...$('chatThread').children].find(m=>m._entry?.role&&m._entry.key===key);
 }
 function setBookmark(key,saved){
  const m=findRow(key),b=m?.querySelector('.bookmark-message');if(!b)return;
  m._entry.saved=saved;
  b.setAttribute('aria-pressed',String(saved));b.title=saved?'Remove bookmark':'Bookmark message';
 }
 function toggleBookmark(key){
  const row=findRow(key);if(!row)return;
  setBookmark(key,!row._entry.saved);
  panels.syncChat(true);
 }
 function bookmarks(){
  const rows=[...$('chatThread').children].filter(m=>m._entry?.saved);
  if(!rows.length)return;
  appMenu.open($('chatBookmarks'),rows.map(m=>({
   text:label(m._entry.text).replace(/^[#>*\s]+/,'')||'Message',
   icon:icon(m._entry.role==='user'?'edit':'thread'),
   run:()=>{
    if(!m.isConnected)return;
    setChatSearch(false);
    m.scrollIntoView({block:'center'});
    m.querySelector('.bookmark-message').focus({preventScroll:true});
    updateChatScroll();
   }
  })),'Bookmarks in this chat','end');
 }
 // Keep the link out of the conversation sent to a model. Only exchanges
 // still present in recent are eligible. Clearing context severs this link.
 const completed=new WeakMap();
 function branch(key){
  const row=findRow(key);if(!row)return;
  if(conversations.length>=maxChats)return toast('Remove a chat to start another.');
  const original=activeChat,next=conversation(),edit=row._entry.role==='user';
  const title=(original.title||'New chat').replace(/^Branch(?: \d+)? · /,'');
  let number=1;
  do{
   next.title=((number===1?'Branch':'Branch '+number)+' · '+title).slice(0,80);
   number++;
  }while(conversations.some(c=>c.title===next.title));
  next.origin=key;
  next.choice=original.choice&&{...original.choice};
  next.include=original.include;next.remember=original.remember;
  if(edit)next.draft=row._entry.text;
  const rows=[...$('chatThread').children];
  const source=rows.slice(0,rows.indexOf(row)+(edit?0:1));
  // Rebuild inert history from the visible words. Never clone undo handles,
  // tool results, choices, error retries, pending questions or scene targets.
  const copies=new Map(),inherited=[];
  for(const m of source){
   const entry=m._entry;
   if(!entry?.role||entry.meta?.say)continue;
   const copy=messageRow(entry.role,entry.text,entry.context);
   next.messages.append(copy);copies.set(m,copy);
   inherited.push({
    role:entry.role==='user'?'user':'assistant',
    text:entry.text,
    engine:entry.role==='user'?'':(entry.context||''),
   });
  }
  if(next.include)for(const turn of original.recent){
   const copy=copies.get(completed.get(turn));
   if(copy){
    const exchange={...turn};next.recent.push(exchange);completed.set(exchange,copy);
   }
  }
  conversations.unshift(next);switchConversation(next);panels.syncChat(true);
  if(!panels.mode&&typeof harnessShell!=='undefined'&&inherited.length)harnessShell.persistBranch?.(next,inherited);
  toast(edit?'Edit the draft here. The original chat is unchanged.':'Branched into a new chat.');
 }
 function originalChat(){
  if(!activeChat.origin)return;
  for(const chat of conversations){
   const row=[...chat.messages.children].find(m=>m._entry?.key===activeChat.origin);
   if(row)return {chat,row};
  }
 }
 function focusOriginal(key){
  const row=findRow(key);if(!row)return;
  setChatSearch(false);
  row.scrollIntoView({block:'center'});
  row.querySelector('.branch-response,.edit-prompt')?.focus({preventScroll:true});
  updateChatScroll();
 }
 function showOriginal(){
  const source=originalChat();if(!source)return;
  const key=source.row._entry.key;
  switchConversation(source.chat);
  if(panels.has('chat')){
   panels.syncChat(true);panels.post('chat-focus',{key},'chat');
  }else focusOriginal(key);
 }
 // The first message waits here. Nothing is sent until Send is pressed.
 // Send takes the words in the box, so an edit made here counts. A message
 // that never reached the box, such as a suggestion, is shown in the card.
 function noticeCard(prompt,boxed=true){
  const m=node('div','chat-message assistant notice'),row=node('div','safety-actions');
  m._entry={notice:prompt,boxed};m.setAttribute('role','group');m.setAttribute('aria-label','What the assistant sends');
  const send=button('Send','Send this message',()=>{
   const field=$('chatPrompt'),text=boxed?field.value:prompt;
   if(!text.trim()){field.focus();return toast('Write a message first.');}
   return act('notice',text);
  });
  send.className='commit';studioSafety.readFirst(m,send);
  row.append(button('Not now','Do not send this message',()=>act('notice','')),send);
  const heading=node('strong','','Before your first message');heading.tabIndex=-1;
  const body=studioSafety.noticeBody();
  body.tabIndex=0;body.setAttribute('role','region');body.setAttribute('aria-label','What is shared');
  m.append(heading,body);
  if(!boxed)m.append(node('p','notice-words','Your message: '+prompt));
  m.append(row);
  return m;
 }
 // One notice at a time, read from its top.
 function notice(prompt,boxed){
  clearNotice();
  const m=noticeCard(prompt,boxed);append(m);jumpToLatest();showNotice(m);
 }
 function showNotice(m){
  const thread=$('chatThread');
  thread.scrollTop+=m.getBoundingClientRect().top-thread.getBoundingClientRect().top-6;
  m.querySelector('strong').focus({preventScroll:true});
 }
 function clearNotice(){
  for(const m of [...$('chatThread').children])if(m._entry?.notice!==undefined)m.remove();
 }
 async function answerNotice(prompt){
  clearNotice();
  if(!prompt)return $('chatPrompt').focus();
  await studioSafety.acknowledge();
  return sendChat(prompt,true);
 }
 function act(kind,value){
  if(panels.mode==='chat')return panels.post('chat-action',{action:'turn',kind,value});
  if(kind==='say')return says.run(value.act,value.id);
  if(kind==='bookmark')return toggleBookmark(value);
  if($('sendChat').disabled)throw Error('Let the current change finish first.');
  if(kind==='branch')return branch(value);
  if(kind==='original'&&value===activeChat.origin)return showOriginal();
  if(kind==='notice')return answerNotice(value);
  if(kind==='undo')return studioCopilot.undo(value);
  if(kind==='reveal')return studioCopilot.reveal(value);
 }
 function toggleUndo(key,undone){
  for(const m of $('chatThread').children){
   const meta=m._entry?.meta;
   if(!key||meta?.record!==key)continue;
   meta.undone=undone;
   const revert=m.querySelector('.revert-change'),text=undone?'Redo':'Undo';
   revert.replaceChildren(icon(undone?'redo':'back'),document.createTextNode(text));
   revert.title=text+' change';revert.setAttribute('aria-label',revert.title);
  }
  panels.syncChat(true);
 }
 function append(row){
  const thread=$('chatThread');
  thread.append(row);
  while(thread.children.length>150){
   const first=thread.firstElementChild;
   if(first._entry?.steps)state.cards.delete(first._entry.key);
   if(first._entry?.meta?.record)activeChat.records.delete(first._entry.meta.record);
   first.remove();
  }
 }
 // One disclosure per turn. Only a whitelisted summary crosses to detached windows.
 function step(card){
  const a=card.arguments||{},r=card.result||{},tool=card.tool;
  const target=label(r.source?.name||r.name||a.name||a.source||a.scene);
  const labels={
   obs_set_scene_item_state:(a.state?.visible??a.visible)===false?'Hide layer':(a.state?.visible??a.visible)===true?'Show layer':'Adjust layer',
   obs_update_source_settings:'Edit layer',obs_set_transform:'Move layer',obs_set_audio_mixer:'Adjust audio',
   obs_add_source:'Add source',obs_create_scene:'Create scene',obs_list_scenes:'List scenes',obs_select_scene:'Switch scene',
   obs_list_cameras:'Find cameras',obs_list_microphones:'Find microphones',studio_grade:'Adjust color',
   studio_propose_edit:'Prepare edit',studio_apply_edit:'Start edit',producer_inspect:'Check editor',
   obs_start_recording:'Start recording',obs_stop_recording:'Stop recording'
  };
  const name=toolLabel(tool).replace(/^studio /,'');
  return {id:card.id||id(),label:card.label||labels[tool]||name.charAt(0).toUpperCase()+name.slice(1),
   status:card.status,detail:label(card.detail||r.error||target)||(Array.isArray(r.scenes)?sceneNames(r.scenes):''),
   duration:card.duration_ms};
 }
 function sceneNames(scenes){
  const names=scenes.map(s=>label(s.name)).filter(Boolean),more=names.length-8;
  return names.slice(0,8).join(', ')+(more>0?' and '+more+' more':'');
 }
 function steps(key,values){
  if(!values?.length)return;
  let group=state.cards.get(key);
  if(!group){
   group=node('details','tool-card');group.open=state.settings?.appearance?.chatTools==='open';
   group.append(node('summary'),node('div','step-list'));group._entry={key,steps:[]};
   state.cards.set(key,group);append(group);
  }
  const items=group._entry.steps;
  for(const v of values){
   const i=items.findIndex(s=>s.id===v.id);
   if(i===-1)items.push(v);else items[i]=v;
  }
  const error=items.some(i=>i.status==='error'),busy=items.some(i=>i.status==='running');
  group.dataset.status=error?'error':busy?'running':'done';
  const title=items.length===1?items[0].label:items.length+' steps';
  const summary=group.querySelector('summary');
  summary.replaceChildren(icon(error?'warn':busy?'more':'check'),node('strong','',title),icon('M8 6l6 6-6 6'));
  if(error)summary.append(node('span','','Check result'));
  const detail=group.querySelector('.step-list');detail.replaceChildren();
  for(const v of items){
   const line=node('div','step-row');
   line.dataset.status=v.status;
   line.append(icon(v.status==='error'?'warn':v.status==='running'?'more':'check'),node('span','',v.label));
   if(v.detail)line.append(node('span','step-detail',v.detail));
   if(v.duration!=null)line.title=v.duration+' ms';
   detail.append(line);
  }
  if(activeChat.follow)jumpToLatest();
 }
 function cards(values){
  if(!values?.length)return;
  steps(activeChat.turn||values[0].id,values.map(step));
 }
 function remember(prompt,reply,row){
  if(!activeChat.include)return syncRecent();
  const turn={user:shortMessage(prompt),assistant:shortMessage(reply)};
  activeChat.recent.push(turn);
  if(row)completed.set(turn,row);
  if(activeChat.recent.length>12)activeChat.recent.shift();
  syncRecent();
 }
 function memory(include){
  activeChat.include=include;
  if(!include){activeChat.anchor=null;activeChat.pending=null;activeChat.recent=[];}
  syncRecent();
 }
 function sync(){
  const count=activeChat.recent.length,include=activeChat.include,b=$('recentScope');
  $('includeRecent').checked=include;
  b.hidden=!count&&!include;
  b.setAttribute('aria-pressed',String(include));
  b.title=include?'Using this conversation · '+count+' recent '+(count===1?'turn':'turns')+'. Click to clear context.':'Keep this conversation in context';
  b.setAttribute('aria-label',b.title);
  b.replaceChildren(icon('thread'));
  if(count)b.append(node('span','',String(count)));
  b.hidden=!count&&include;

 }
 function install(){
  const row=$('chatForm').querySelector('.model-row');
  $('chatContext').prepend(icon('layer'));row.append($('recentScope'));sync();
  const quick=action('add','New chat',()=>panels.mode==='chat'?panels.post('chat-action',{action:'new'}):newConversation(),'quick-chat');
  const marked=action('bookmark','Bookmarks in this chat',bookmarks);
  marked.id='chatBookmarks';marked.setAttribute('aria-haspopup','menu');marked.setAttribute('aria-expanded','false');
  $('findChat').before(quick,marked);
  const menu=node('div','chat-tools');menu.id='chatToolsMenu';menu.hidden=true;
  const more=action('more','Conversation options',()=>open(menu.hidden),'chat-more');
  more.setAttribute('aria-expanded','false');more.setAttribute('aria-controls',menu.id);
  const bar=$('aiPanel').querySelector('.chat-bar');
  const buttons=[...bar.querySelectorAll('#chatAccount,#chatMode,.pop-button')];
  for(const b of buttons){
   const text=node('span','',b.title||b.getAttribute('aria-label'));b.append(text);
   b.addEventListener('click',()=>open(false));menu.append(b);
  }
  const toggle=menu.querySelector('#chatMode');
  toggle.querySelector('span').textContent='Return to Studio';toggle.hidden=panels.mode!=='chat';
  const original=action('back','Go to original message',()=>{open(false);act('original',activeChat.origin);});
  original.id='chatOriginal';original.append(node('span','','Go to original message'));
  original.hidden=true;menu.prepend(original);
  $('aiClose').before(more);bar.after(menu);
  function open(show){
   menu.hidden=!show;more.setAttribute('aria-expanded',String(show));
   if(show){
    if(!$('chatList').hidden)showChatList(false);
    original.hidden=panels.mode==='chat'?!activeChat.origin:!originalChat();
    original.disabled=$('sendChat').disabled;
    [...menu.querySelectorAll('button:enabled')].find(b=>b.getClientRects().length)?.focus({preventScroll:true});
   }
  }
  document.addEventListener('pointerdown',e=>{if(!menu.hidden&&!menu.contains(e.target)&&!more.contains(e.target))open(false);},true);
  document.addEventListener('keydown',e=>{
   if(e.key==='Escape'&&!menu.hidden){e.preventDefault();e.stopImmediatePropagation();open(false);more.focus();}
  },true);
  $('aiPanel').addEventListener('focusout',e=>{if(!menu.hidden&&e.relatedTarget&&!menu.contains(e.relatedTarget)&&!more.contains(e.relatedTarget))open(false);});
 }
 return {install,notice,noticeCard,message,cards,steps,act,toggleUndo,remember,memory,sync,id,copyButton,draft,originalChat,focusOriginal,setBookmark};
})();
