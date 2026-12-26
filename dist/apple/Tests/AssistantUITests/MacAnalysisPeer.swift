#if os(macOS)
import Foundation

/// Load the checked-in page peer and native entry without a network or a build
/// of the app. Only the wasm session and the host it talks to are fixtures.
/// Resolve static module imports in memory, including the peer/workspaces cycle.
enum MacAnalysisPeer {
    static let imports = Result<String, Error> {
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<5 { root.deleteLastPathComponent() }
        let web = root.appendingPathComponent("crates/core/tilo-browser-runtime/web")
        var imports: [String: String] = [:]
        var pending: Set<String> = ["peer.mjs", "native-host.mjs"]
        while let name = pending.popFirst() {
            if imports[name] != nil { continue }
            let source = try String(contentsOf: web.appendingPathComponent(name), encoding: .utf8)
            let adjusted = source.replacing(/\b(from|import)\s*['"]\.\/([\w-]+\.mjs)['"]/) { hit in
                let dependency = String(hit.2)
                pending.insert(dependency)
                return "\(hit.1) '\(dependency)'"
            }
            imports[name] = "data:text/javascript;base64," + Data(adjusted.utf8).base64EncodedString()
        }
        let bytes = try JSONEncoder().encode(["imports": imports])
        return String(decoding: bytes, as: UTF8.self)
    }

    static let start = #"""
    const {connectPeer} = await import('peer.mjs');
    const {deviceEntry} = await import('native-host.mjs');
    const seen = new Set(), pending = new Map(), hostCert = {device_public_key:[1]};
    window.wire = [];
    const session = {
      id:1, joinWorkspace(){}, subscribe(){}, dispose(){}, releaseAction(){return unknown()},
      analysisFullVersion:records.full,
      ...(!records.oldWasm && {analysisNoteOrigin:true}),
      analysisAdmitted:(w,p,h) => !records.retired && w === workspace && p === person && h === '01',
      snapshot:() => JSON.stringify({phase:'ready',deviceId:'dd',health:{version:1,
        admission:{phase:'ready'},transport:{phase:'connected',authenticated:true}}}),
      async actionMessage(w, p, message, destination) {
        if (w !== workspace || p !== person || destination != null) return unknown();
        const {Invoke,Observe,ResourceRead} = JSON.parse(message);
        if (ResourceRead) {
          const {record} = ResourceRead.read;
          if (!record.startsWith('derived:tilo.workspace.agent@')) return unknown();
          const agents = records.created ? [{id:records.primaryID ?? primary.id,acts_for:person,state:records.primaryState}] : [];
          if (records.onRoster) records.onRoster(peer);
          const recordsRead = {records:[{record,value:{agents}}]};
          return JSON.stringify({ResourceReading:{result:{Ok:JSON.stringify(recordsRead)}}});
        }
        if (Observe) {
          const id = Observe.invocation, update = pending.get(id);
          if (!update) return unknown();
          pending.delete(id);
          wire.push('observe:' + update.action);
          if (records.onObserve) await records.onObserve(update.action, peer);
          const invocation = update.wrong ? crypto.randomUUID() : id;
          return JSON.stringify({Update:{invocation:id,state:{update:{invocation,state:'succeeded',output:update.output}}}});
        }
        if (!Invoke || seen.has(Invoke.invocation)) return unknown();
        const {target,invocation,argument} = Invoke, {resource,action} = target.address;
        seen.add(invocation);
        wire.push(action);
        const args = argument === 'None' ? null : argument.Json;
        const creation = target.provider === 'tilo.workspace' && action === 'create' &&
          resource === 'workspace.permissions:' + workspace + '/agents';
        const reply = await device.invoke(creation ? {address:{resource:'chat.agent',action:'create-agent'}} : target, args);
        if (reply.rejected) return JSON.stringify({Receipt:{invocation,status:{Rejected:{error:reply.rejected}}}});
        if (action === 'analysis-offer' && args?.checkNoteOrigin) {
          if (records.retireDuringProbe) records.retired = true;
          if (records.probeTimeout) {
            const now = Date.now();
            Date.now = () => now + 85000;
          }
          if (records.foreignProbe || records.observeProbe) {
            pending.set(invocation,{action,output:reply.output,wrong:records.foreignProbe});
            return JSON.stringify({Receipt:{invocation,status:'Accepted'}});
          }
        }
        if (resource === 'assistant.context' && (action === 'analyze-once' || action === 'status' ||
            (action === 'sync' && records.observeSync))) {
          if (action === 'analyze-once' && records.late) {
            const now = Date.now();
            Date.now = () => now + 85000;
          }
          if (action === 'status' && records.move) peer.userPublicKey = 'aa'.repeat(32);
          const wrong = action === 'status' && records.attempt && records.foreign || action === 'sync' && records.foreignSync;
          pending.set(invocation,{action,output:reply.output,wrong});
          return JSON.stringify({Receipt:{invocation,status:'Accepted'}});
        }
        return JSON.stringify({Receipt:{invocation,status:{Completed:{output:reply.output}}}});
      }
    };
    const peer = await connectPeer({
      origin:'https://tilo.test', userPublicKey:person, workspace, label:'Fixture', live:false, voice:false,
      hostInfo:{hostCert,address:{endpointAddr:{}}}, store:{async get(){},async put(){}},
      deviceCertificate:JSON.stringify({cert:{},hostCert}),deviceKey:{kind:'webcrypto-ed25519'},
      runtime:{WasmPeer:{start:()=>session},reconnectCertificate:()=>'admitted',hostRefusal:s=>s},
      fetch:async()=>{throw Error('offline')}
    });
    const entry = deviceEntry({peer,ownWorkspace:device.ownWorkspace});
    if (records.oldPage) {
      const {analysisOwnerSync, ...legacy} = entry;
      tiloNativeHost.device(Object.freeze(legacy));
    } else tiloNativeHost.device(entry);
    """#
}
#endif
