(()=>{
// The entry pages' start of the runtime, inlined verbatim into each right
// after the link scrubber, before any module loads. The runtime module is
// most of a first visit's download. Left to the page's modules (host.mjs
// calls init once they all loaded and ran), its compile starts only then;
// streamed from here it compiles while it downloads and while the modules
// load. host.mjs takes the compiled module; where this did not run or
// failed, init fetches and compiles the module itself as before.
try{
 var hint=document.querySelector('link[rel="preload"][href$="tilo_browser_runtime_bg.wasm"]');
 if(!hint)return;
 // Only the desktop entry gates its preload. A remembered membership
 // may open a hosted workspace, and a fresh browser may only need
 // the public wait list. Both decide before fetching the runtime.
 if(hint.media==='not all'){
  try{
   if(['','#','#/'].includes(location.hash)&&!Object.keys(globalThis.__tiloLinkSecrets||{}).length&&
      new URLSearchParams(location.search).get('peer')!=='browser'&&
      localStorage.getItem('tilo-web-peer')!=='browser'&&
      (localStorage.getItem('tilo-host-memberships')||
       (typeof globalThis.indexedDB?.databases==='function'&&!localStorage.getItem('tilo-setup')&&
        !localStorage.getItem('tilo-entered-workspaces')))){
    globalThis.__tiloStartModule=null;
    return;
   }
  }catch(error){}
  hint.media='all';
 }
 if(typeof WebAssembly!=='object'||typeof WebAssembly.compileStreaming!=='function')return;
 // The preload's own request (cors, same-origin credentials), so this takes
 // its response rather than downloading the module a second time.
 var compiled=WebAssembly.compileStreaming(fetch(hint.href,{mode:'cors',credentials:'same-origin'}));
 compiled.catch(function(){});
 globalThis.__tiloStartModule=compiled;
}catch(error){}
})();
