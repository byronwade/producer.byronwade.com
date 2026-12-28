"""Chat acceptance on Studio's real pages with synthetic capture and local replies.

Set PRODUCER_ARTIFACT_DIR to a test directory and PRODUCER_VERIFY_EXE to the
Producer build. PRODUCER_UI_DIR may point to the checkout's studio-ui folder.
"""
import json
from verify_review_ui import ARTIFACTS, server, studio, wait_for

OUT = ARTIFACTS/'chat-ui'
OUT.mkdir(parents=True, exist_ok=True)

# No live sign-in or model calls. Keep a record of exactly what would be sent.
FIXTURE = r"""()=>{
 window.turns=[];
 const fetchReal=window.fetch;
 window.fetch=async(url,opts)=>{
  if(url!=='/api/chat/stream')return fetchReal(url,opts);
  const args=JSON.parse(opts.body).args;
  turns.push(args);
  const reply=turns.length===1
    ?'## First eight seconds\n\n| Time | Camera | Action |\n| :--- | --- | ---: |\n| 00:00 | **Wide** | Establish the bench |\n| 00:02 | Overhead | Pick up the wrench |\n| 00:05 | Main | Introduce the repair |\n\nKeep the cut on movement.'
    :'Hold on the **wide shot** until the first word.\n\n> Cut on movement.\n\n'+'~~~text\n'+'wide <img src=x onerror=alert(1)>'+'\n~~~';
  const event={type:'complete',result:{reply,cards:[],engine:'Fixture'}};
  return new Response('data: '+JSON.stringify(event)+'\n\n');
 };
 if (typeof harnessShell !== 'undefined') harnessShell.setView('artifact');
 studio.toggleAI(true);
}"""

def open_chat(page):
    page.evaluate(FIXTURE)
    page.locator('#chatPrompt').wait_for()
    page.evaluate('document.fonts.ready')

def send(page, text):
    old = page.evaluate('turns.length')
    page.locator('#chatPrompt').fill(text)
    page.locator('#sendChat').click()
    wait_for(page, f"turns.length==={old+1} && !document.getElementById('sendChat').disabled", 8)

def branch_and_search(page):
    open_chat(page)
    send(page, 'Plan the first eight seconds of the repair video.')
    assert page.locator('.reply-body table tbody tr').count() == 3, 'Shot list should be a table'
    assert page.locator('.reply-body th[scope=col]').count() == 3
    assert page.locator('.reply-body td strong').inner_text() == 'Wide'
    page.evaluate("""()=>{
      studioChats.rename(activeChat,'Opening sequence');
      chatUI.steps('read',[{id:'read',label:'Checked scenes',status:'done'}]);
      activeChat.choice={model:'model-fixture'};
      activeChat.remember=false;
      selectContext('scene','Main camera',null)
    }""")
    send(page, 'Which transition would you use?')
    assert page.locator('.reply-body blockquote').inner_text() == 'Cut on movement.'
    assert page.locator('.reply-body img,.reply-body script').count() == 0
    page.evaluate("Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async s=>{window.copied=s}}})")
    page.get_by_role('button', name='Copy code').click()
    assert page.evaluate('window.copied') == 'wide <img src=x onerror=alert(1)>'
    page.locator('.copy-prompt').last.click()
    assert page.evaluate('window.copied') == 'Which transition would you use?'
    prompt = page.locator('#chatPrompt')
    prompt.fill('Keep my unfinished thought')
    page.locator('.reply-body blockquote').evaluate("""e=>{
        const r=new Range();r.selectNodeContents(e);
        getSelection().removeAllRanges(); getSelection().addRange(r);
    }""")
    page.locator('.quote-response').last.click()
    assert prompt.input_value() == 'Keep my unfinished thought\n\n> Cut on movement.\n\n'
    prompt.fill('Keep my unfinished thought')
    page.locator('.bookmark-message').first.press('Enter')
    page.locator('#chatBookmarks').click()
    page.locator('#appMenu [role=menuitem]').first.press('Enter')
    assert page.locator('.bookmark-message').first.evaluate('e=>e===document.activeElement')
    page.locator('.branch-response').first.click()
    assert page.locator('#chatThread .chat-message').count() == 2
    assert page.locator('#chatThread .tool-card, #chatThread .revert-change').count() == 0
    assert page.locator('#chatBookmarks').is_hidden() and prompt.input_value() == ''
    assert page.evaluate("""activeChat.recent.length===1 && activeChat.choice.model==='model-fixture' &&
        activeChat.remember===false && activeChat.context.kind==='studio' &&
        activeChat.records.size===0 && state.cards.size===0 && turns.length===2""")
    assert page.locator('#chatContext').is_hidden()
    page.locator('.chat-more').click()
    page.locator('#chatOriginal').click()
    assert page.locator('.branch-response').first.evaluate('e=>e===document.activeElement')
    assert prompt.input_value() == 'Keep my unfinished thought'
    page.locator('.branch-response').first.click()
    assert page.evaluate("activeChat.title==='Branch 2 · Opening sequence'")
    page.locator('#chatListToggle').click()
    query = page.get_by_role('searchbox', name='Search chats')
    query.fill('transition')
    assert page.locator('.session-item').count() == 1
    page.locator('#aiPanel').screenshot(path=OUT/'search.png', animations='disabled')
    query.press('Enter')
    assert page.locator('#chatThread .hit').count() == 1
    assert page.evaluate("!CSS.highlights || CSS.highlights.get('chat-match')?.size===1")
    assert page.locator('#prevHit').get_attribute('aria-disabled') == 'true'
    search = page.locator('#chatQuery')
    search.fill('eight')
    assert page.locator('#hitCount').inner_text() == '1 / 2'
    assert page.locator('#nextHit').get_attribute('aria-disabled') == 'false'
    search.press('Enter')
    assert page.locator('#hitCount').inner_text() == '2 / 2'
    search.press('Shift+Enter')
    assert page.locator('#hitCount').inner_text() == '1 / 2'
    search.fill('not in this conversation')
    assert page.locator('#hitCount').inner_text() == 'None'
    assert page.locator('#nextHit').get_attribute('tabindex') == '-1'
    search.fill('---')
    assert page.locator('#hitCount').inner_text() == 'None', 'Table delimiters are not visible content'
    search.fill('Copy code')
    assert page.locator('#hitCount').inner_text() == 'None', 'Actions must not appear in search results'
    search.fill('Time Camera')
    assert page.locator('#hitCount').inner_text() == '1 / 1'
    assert page.locator('.hit.word-hit').count() == 0, 'Cross-cell searches highlight the whole turn'
    search.fill('transition')
    assert prompt.input_value() == 'Keep my unfinished thought'
    assert page.locator('#chatBookmarks').is_visible()
    page.keyboard.press('Escape')
    assert page.locator('#chatSearchRow').is_hidden()
    assert page.evaluate("!CSS.highlights?.has('chat-match')")
    page.locator('.edit-prompt').last.click()
    assert prompt.input_value() == 'Which transition would you use?'
    assert page.evaluate('turns.length===2 && activeChat.recent.length===1')
    assert page.locator('.chat-message.user').count() == 1
    assert page.locator('.tool-card').count() == 0
    send(page, 'Describe the opening another way.')
    assert page.evaluate('turns.at(-1).context.previous_exchanges.length===1')
    assert 'transition' not in json.dumps(page.evaluate('turns.at(-1).context.previous_exchanges'))
    page.evaluate('chatUI.memory(false); chatUI.memory(true)')
    page.locator('.branch-response').first.click()
    assert page.evaluate('activeChat.recent.length===0'), 'Cleared context must stay cleared'
    page.evaluate('while(conversations.length<maxChats)conversations.push(conversation())')
    prompt.fill('At the limit')
    page.locator('.branch-response').first.click()
    assert page.evaluate('conversations.length===maxChats') and prompt.input_value() == 'At the limit'

def shortcuts(page):
    open_chat(page)
    prompt = page.locator('#chatPrompt')
    page.locator('#chatWelcome button').first.click()
    assert prompt.input_value() and page.evaluate('turns.length===0')
    prompt.fill('/')
    page.locator('#contextMatches [role=option]').first.wait_for()
    assert page.locator('#chatWelcome button').first.is_hidden()
    assert page.locator('#contextMatches').evaluate('e=>e.scrollHeight<=e.clientHeight')
    page.locator('#aiPanel').screenshot(path=OUT/'shortcuts.png', animations='disabled')
    prompt.fill('/shot')
    page.locator('#contextMatches [role=option]').first.wait_for()
    page.keyboard.down('Enter')
    page.keyboard.down('Enter')
    page.keyboard.up('Enter')
    assert 'shot' in prompt.input_value().lower() and not prompt.input_value().startswith('/')
    assert page.evaluate('turns.length===0') and page.locator('#contextPicker').is_hidden()
    prompt.fill('@')
    page.locator('#contextMatches [role=option]').first.wait_for()
    prompt.press('ArrowDown')
    prompt.press('Tab')
    assert prompt.input_value() == '' and page.locator('#chatContext').is_visible()
    prompt.fill('https://example.org/shot')
    assert page.locator('#contextPicker').is_hidden()
    prompt.fill('/obs_list_scenes')
    assert page.locator('#contextPicker').is_hidden()
    prompt.fill('/')
    prompt.press('Escape')
    assert prompt.input_value() == '/' and page.locator('#contextPicker').is_hidden()
    assert page.evaluate('turns.length===0')
    prompt.fill('🎬'*4000)
    assert prompt.get_attribute('aria-invalid') != 'true'
    prompt.fill('🎬'*4001)
    assert page.locator('#chatLength').is_visible()
    assert prompt.get_attribute('aria-invalid') == 'true'
    prompt.press('Enter')
    assert page.evaluate('turns.length===0')
    prompt.fill('A short draft')
    assert page.locator('#chatLength').is_hidden() and prompt.get_attribute('aria-invalid') != 'true'

def history_and_actions(page):
    open_chat(page)
    page.evaluate("""()=>{
      for(let i=0;i<77;i++){
        chatMessage('user','Which camera for take '+i+'?');
        const answer=chatMessage('assistant','Use the wide shot for take '+i+'.','Local');
        chatUI.remember('Take '+i,'Wide shot '+i,answer);
      }
      studioChats.rename(activeChat,'Opening takes');
      chatMessage('assistant','Adjusted the title.','Local',{
        record:'example',target:{name:'Main camera'},options:[{title:'Try again'}]});
    }""")
    assert page.locator('#chatThread > *').count() == 150
    assert page.evaluate("activeChat.recent.length===12 && activeChat.recent[0].user==='Take 65'")
    assert page.locator('.show-change').is_visible() and page.locator('.revert-change').is_visible()
    page.evaluate("chatUI.toggleUndo('example',true)")
    assert page.locator('.revert-change').get_attribute('aria-label') == 'Redo change'
    page.evaluate("chatUI.toggleUndo('example',false)")
    assert page.locator('.revert-change').get_attribute('aria-label') == 'Undo change'
    page.locator('#chatThread').evaluate('e=>e.scrollTop=300')
    page.locator('#chatLatest').wait_for()
    page.evaluate('window.originChat=activeChat;newConversation();switchConversation(originChat)')
    assert abs(page.locator('#chatThread').evaluate('e=>e.scrollTop')-300) < 2
    page.locator('#chatLatest').click()
    assert page.locator('#chatThread').evaluate('e=>e.scrollHeight-e.clientHeight-e.scrollTop<3')
    page.locator('.branch-response').last.click()
    assert page.locator('#chatThread .revert-change,#chatThread .show-change,#chatThread .answer-options').count() == 0
    assert page.evaluate('activeChat.recent.length===12 && turns.length===0')
    page.locator('.branch-response').first.click()
    assert page.evaluate('activeChat.recent.length===0'), 'An expired turn must not come back'

def progress_and_stop(page):
    open_chat(page)
    page.evaluate(r"""()=>{
      const normal=window.fetch, encode=new TextEncoder();
      let stream;
      const emit=event=>stream.enqueue(encode.encode('data: '+JSON.stringify(event)+'\n\n'));
      window.fetch=async(url,opts)=>{
        if(url==='/api/chat/stream')return new Response(new ReadableStream({start(c){
          stream=c;emit({type:'progress',stage:'accepted'});
          emit({type:'model_delta',characters:8,total_characters:8});
        }}));
        if(url==='/api'&&JSON.parse(opts.body).op==='cancel_ai'){
          emit({type:'error',error:'AI turn cancelled'});stream.close();
          window.fetch=normal;
          return Response.json({ok:true,result:{cancelled:true}});
        }
        return normal(url,opts);
      };
    }""")
    prompt = page.locator('#chatPrompt')
    prompt.fill('How would you introduce the topic?')
    prompt.press('Enter')
    pending = page.locator('.chat-pending[data-elapsed]')
    pending.wait_for()
    assert pending.inner_text() == 'Writing reply…'
    assert page.locator('#chatListToggle').is_disabled()
    assert pending.evaluate("e=>getComputedStyle(e,'::before').animationName==='none'")
    prompt.fill('Keep the next draft safe.')
    page.locator('#stopChat').click()
    page.locator('.chat-stopped').wait_for()
    page.locator('#sendChat').wait_for()
    assert prompt.input_value() == 'Keep the next draft safe.'
    assert page.locator('.chat-pending').count() == 0
    assert page.locator('#chatListToggle').is_enabled()
    assert page.evaluate('activeChat.recent.length===0')
    send(page, 'Can you suggest a different introduction?')
    assert page.evaluate('activeChat.recent.length===1')

def touch_and_layout(page):
    open_chat(page)
    panel = page.locator('#aiPanel')
    assert panel.bounding_box()['width'] == 390
    assert page.locator('#chatWelcome button').count() == 3
    await_layout = """()=>['aiPanel','chatThread','chatForm','chatPrompt'].every(id=>{
      const e=document.getElementById(id),r=e.getBoundingClientRect();
      return r.left>=0&&r.right<=innerWidth+1&&r.bottom<=innerHeight+1&&e.scrollWidth<=e.clientWidth+1;
    })"""
    send(page, 'Plan the first eight seconds of the repair video.')
    actions = page.locator('.prompt-actions')
    assert actions.evaluate("e=>getComputedStyle(e).opacity==='1'")
    assert page.locator('.copy-prompt').bounding_box()['height'] >= 36
    assert page.evaluate(await_layout)
    page.locator('.bookmark-message').last.tap()
    assert page.locator('#chatBookmarks').is_visible()
    page.screenshot(path=OUT/'mobile.png', animations='disabled')
    assert page.evaluate("""()=>{
      const rec=document.querySelector('#recordQuick'),
        live=document.querySelector('#goLive'),panel=document.querySelector('#aiPanel');
      rec.classList.add('on');live.classList.add('on');
      const fits=[rec,live].every(b=>{
        const r=b.getBoundingClientRect();
        return b.checkVisibility({visibilityProperty:true})&&r.left>=0&&r.right<=innerWidth&&
          r.bottom<=panel.getBoundingClientRect().top&&document.elementFromPoint(r.x+3,r.y+3)?.closest('button')===b;
      });
      rec.classList.remove('on');live.classList.remove('on');
      return fits;
    }"""), 'Recording and live controls must stay operable above narrow chat'
    page.evaluate("""()=>{document.documentElement.dataset.theme='light';
      chatMessage('assistant','## Lighting plan\\n\\n| Shot | Adjustment |\\n|---|---|\\n| Wide | '+ 'a'.repeat(300)+' |\\n\\n~~~js\\n'+ 'b'.repeat(300)+'\\n~~~','Local');
    }""")
    assert page.evaluate(await_layout), 'Long cells and code must scroll inside the message'
    assert page.locator('.reply-table').last.evaluate('e=>e.scrollWidth>e.clientWidth')
    page.locator('#aiClose').tap()
    assert panel.is_hidden() and page.locator('#titlebar').is_visible()
    page.evaluate('studio.toggleAI(true)')
    assert page.locator('#chatBookmarks').is_visible()

def main():
    with server() as (browser, url):
        for case, size, options in [
            (branch_and_search, (1440, 900), {}),
            (shortcuts, (1440, 900), {}),
            (history_and_actions, (1440, 900), {}),
            (progress_and_stop, (960, 540), {'reduced_motion': 'reduce'}),
            (touch_and_layout, (390, 844), {'has_touch': True}),
        ]:
            with studio(browser, url, size, **options) as page:
                case(page)
                print(case.__name__, 'passed', flush=True)

if __name__ == '__main__':
    main()
