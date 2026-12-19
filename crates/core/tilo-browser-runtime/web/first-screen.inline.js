(()=>{
// Resume a connection the person already began. A new visitor goes
// directly to their workspace after admission. Invitations, pairing
// links and embedded pages keep their own destination.
var root=document.documentElement,secrets=globalThis.__tiloLinkSecrets||{};
var fresh=function(){
 var kept=['tilo-host-memberships','tilo-entered-workspaces'];
 for(var i=0;i<kept.length;i++)if(localStorage.getItem(kept[i]))return false;
 return true;
};
var bare=!(location.hash.length>1&&location.hash!=='#/');
if(Object.keys(secrets).length){
 try{if(secrets.invite&&!localStorage.getItem('tilo-setup')&&fresh())localStorage.setItem('tilo-setup',JSON.stringify({step:'later',at:Date.now()}));}catch(e){}
 return;
}
if(/[?&](embed|workspace|workspaceName|invite)(=|&|$)/.test(location.search))return;
var setup=null;
try{
 setup=JSON.parse(localStorage.getItem('tilo-setup')||'null');
 if(!setup||typeof setup!=='object'||typeof setup.step!=='string'){
  setup=null;
  if(!bare||!fresh())return;
  // Wait for admission before opening a personal workspace. The agent
  // connection screen is available from Devices and access on demand.
  root.setAttribute('data-first-screen-hold','');
  return;
 }else if(setup.step==='later'||setup.step==='start'){
  if(bare&&fresh())root.setAttribute('data-first-screen-hold','');
  return;
 }
}catch(e){return;}
if(setup.step==='done')return;
var now=Date.now(),code=setup.code,offer=setup.offer,step=setup.step;
// A code that ran out while nobody looked has run out now.
if(step==='waiting'&&code&&!(setup.polled&&setup.polled.resolved)&&code.expiresAt<=now)step='expired';
if(step!=='waiting'&&step!=='expired'&&step!=='connected'&&step!=='opening')step='';
root.setAttribute('data-first-screen',step==='opening'?'connected':step);
// What the screen showed last, painted once its markup is parsed
// (index.html calls this right after it), so a resumed setup shows its
// step at the first frame; first-screen.mjs takes over and asks the host.
globalThis.__tiloSetupPaint=function(){
 var $=function(id){return document.getElementById(id);},screen=$('first-screen'),shown={};
 // What the screen showed last, kept apart from the setup (first-screen.mjs `SHOWN`), for the code it was drawn for.
 try{var drawn=JSON.parse(localStorage.getItem('tilo-setup-shown')||'null');if(drawn&&typeof drawn==='object'&&(drawn.code||null)===((code&&code.code)||null))shown=drawn;}catch(e){}
 // The prompt breaks only between its words, as first-screen.mjs `showPrompt` writes it.
 var put=function(id,text){var at=$(id);at.textContent='';String(text||'').split(/( +)/).forEach(function(part){if(!part)return;if(/^ +$/.test(part)){at.appendChild(document.createTextNode(part));return;}var word=document.createElement('span');word.className='fr-word';word.textContent=part;at.appendChild(word);});};
 if(!screen)return;
 var fresh=offer&&offer.expiresAt-now>60000&&shown.offer?shown.offer:'';
 screen.dataset.mode=shown.mode==='sign-in'?'sign-in':'setup';
 if(step===''){if(fresh){put('first-screen-offer',fresh);$('first-screen-offer-note').textContent='';screen.dataset.setup='ready';}return;}
 if(step==='connected'||step==='opening'){
  screen.dataset.skipped=String(!shown.heading);
  $('first-screen-connected').textContent=shown.heading||'Opening your workspace';
  if(!shown.heading)$('first-screen-done-lead').textContent='';
  return;
 }
 screen.dataset.manual=String(setup.manual===true);
 if(step==='expired'){put('first-screen-prompt',fresh);return;}
 put('first-screen-prompt',shown.prompt);
 screen.dataset.copied=String(setup.copied===true);
 // An agent took the code without a copy: the heading says what it is doing.
 screen.dataset.handed=String(setup.handed===true);
 var who=(setup.polled&&setup.polled.agent)||'Your agent',names=screen.querySelectorAll('.fr-hand-agent');
 for(var j=0;j<names.length;j++)names[j].textContent=who;
 var lines=shown.lines||[],list=$('first-screen-steps');
 for(var i=0;i<lines.length;i++){
  var line=lines[i],item=document.createElement('li');
  item.className=line.done?'done':line.act?'act':line.wait?'wait':line.failed?'failed':'now';
  item.textContent=line.text;list.appendChild(item);
 }
 if(code&&!(setup.polled&&setup.polled.resolved)){
  var minutes=Math.max(1,Math.ceil((code.expiresAt-now)/60000));
  $('first-screen-left').textContent='Works once, for '+(minutes===1?'1 more minute':minutes+' more minutes')+'.';
 }
 $('first-screen-net').textContent='Checking with '+location.host+'…';
};
// The screen is here before its module is: a press on one of its buttons
// before then is kept, and the module presses it again once it can answer,
// so a person who clicks at once is not ignored.
var early=globalThis.__tiloFirstScreenEarly=[];
document.addEventListener('click',function(e){
 if(globalThis.__tiloFirstScreenReady)return;
 var b=e.target&&e.target.closest&&e.target.closest('#first-screen button[id]');
 if(b)early.push(b.id);
},true);
})();
