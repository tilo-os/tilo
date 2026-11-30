import AssistantClosed
import AssistantCore
import Foundation
import TiloLive

extension TiloSource {
    func followTold() {
        guard !followsTold, !toldRefused, case .open = engine.state else { return }
        followsTold = true; let engine = engine, device = deviceName
        Task { [weak self] in
            var waits = false, quick = 0, pause = self?.firstPause ?? .seconds(1)
            if let self, self.toldFresh { self.toldFresh = false; await self.readSince(); waits = true }
            while let place = self?.toldUpTo {
                let asked = ContinuousClock.now
                do {
                    let read = try await engine.told(after: place, waiting: waits ? .seconds(10) : nil, device: device)
                    guard let self else { return }
                    self.toldUpTo = max(self.toldUpTo, read.newest); let before = !self.toldRead; self.toldRead = true
                    if read.told.isEmpty {
                        if waits, ContinuousClock.now - asked < .seconds(1) { quick += 1; if quick >= 3 { self.toldRefused = true; break } } else { quick = 0 }
                    } else {
                        quick = 0; self.ingestTold(read.told)
                        if before { for chat in Array(self.feeds.keys) { self.feeds[chat]?.told = false } }
                        await self.look(); if waits { await self.readTasks(); await self.readDay() }
                    }
                    if !waits { await self.readSince() }
                    waits = true; pause = self.firstPause
                } catch TiloEngine.Problem.refused(let code, _) where Self.offersNone(code) { self?.toldRefused = true; break }
                catch TiloEngine.Problem.notOpen { break }
                catch { try? await Task.sleep(for: pause); pause = min(pause * 2, .seconds(60)); guard let self, case .open = self.engine.state else { break } }
            }
            self?.followsTold = false
        }
    }

    func readToldOnce() async {
        guard !toldRead, case .open = engine.state else { return }
        do {
            let read = try await engine.told(after: toldUpTo, device: deviceName)
            toldRead = true; toldFresh = true; toldUpTo = max(toldUpTo, read.newest); ingestTold(read.told)
        } catch TiloEngine.Problem.refused(let code, _) where Self.offersNone(code) { toldRefused = true } catch {}
    }

    private func ingestTold(_ things: [ToldThing]) {
        for t in things {
            if (latestToldByID[t.id]?.place ?? .min) < t.place { latestToldByID[t.id] = t }
            if let message = t.message { toldByMessage[message] = t }
        }
        toldSince = toldSince?.updated(with: things); saySince()
    }

    private func readSince() async {
        do { toldSince = try await engine.toldSinceLeft()?.updated(with: Array(latestToldByID.values)); sinceAgain.settle() }
        catch TiloEngine.Problem.refused(let code, _) where Self.offersNone(code) { toldSince = nil; sinceAgain.settle() }
        catch TiloEngine.Problem.notOpen { sinceAgain.settle() }
        catch { sinceAgain.later(first: firstPause) { [weak self] in await self?.readSince() } }
        saySince()
    }

    func saySince() { let said = toldSince.map { Self.since($0, shown: toldShown) }; since.set(said?.isEmpty == false ? said : nil) }
    public nonisolated func sinceLeft() -> AsyncStream<SinceLeft?> { since.stream() }

    public func register(_ address: PushAddress) async {
        guard closedKeys != nil else { return }
        switch address.use {
        case .notices: self.address = address; addressHanded = false; await handAddress()
        case .activityStart: activityStartAddress = address
        case .activity(let name): activityAddresses[name] = address
        }
    }
    public func unregister() async {
        address = nil; activityStartAddress = nil; activityAddresses = [:]; addressHanded = false; handing.settle()
        if closedKeys != nil { try? await engine.unregisterAddress() }
    }

    func handAddress() async {
        guard let closedKeys, let address, !addressHanded, person != nil, case .open = engine.state else { return }
        var key = closedKey ?? closedKeys.read()
        if key == nil { let made = ClosedKey.made(); guard (try? closedKeys.keep(made)) != nil else { return }; key = made }
        guard let key else { return }; closedKey = key; let handed = key.handedOver
        do {
            try await engine.registerAddress(token: address.token, service: address.service.rawValue, app: address.app, p256dh: handed.p256dh, auth: handed.auth)
            addressHanded = true; handing.settle(); await look()
        } catch TiloEngine.Problem.refused(let code, _) where Self.offersNone(code) { handing.settle() }
        catch TiloEngine.Problem.notOpen { handing.settle() }
        catch { handing.later(first: firstPause) { [weak self] in await self?.handAddress() } }
    }

    func forgetClosedKey() { closedKeys?.forget(); closedKey = nil; addressHanded = false; activityStartAddress = nil; activityAddresses = [:] }
    public func seen(_ item: Item.ID, in chat: Chat) async { guard let told = toldPieces[chat]?[item] else { return }; toldPieces[chat]?[item] = nil; await saySeen(told, by: "opened") }
    private func saySeen(_ told: String, by how: String) async { if unheard[told] == nil || how != "opened" { unheard[told] = how }; await sayUnheard() }

    private func sayUnheard() async {
        guard !saysSeen else { return }; saysSeen = true; defer { saysSeen = false }
        var owed = false
        while !owed, !unheard.isEmpty {
            for (told, how) in unheard.sorted(by: { $0.key < $1.key }) {
                if toldByMessage.values.contains(where: { $0.id == told && $0.isSettled }) { unheard[told] = nil; continue }
                do { try await engine.acknowledge(told: told, by: how, device: deviceName); unheard[told] = nil }
                catch TiloEngine.Problem.refused(let code, _) where Self.offersNone(code) { unheard[told] = nil }
                catch { owed = true }
            }
        }
        guard owed else { return hearing.settle() }
        hearing.later(first: firstPause) { [weak self] in await self?.sayUnheard() }
    }

    public func take(_ offer: Offer.ID, of item: Item.ID, in chat: Chat) async throws {
        guard let told = toldOffered[chat]?[item], let wanted = told.offers.first(where: { $0.id == offer.value }), Self.mayPress(wanted) else {
            throw SourceProblem.refused("This is no longer offered")
        }
        if wanted.action == "answer-question", let msg = wanted.arguments["message"]?.string, let words = wanted.arguments["answer"]?.string {
            try await answer(msg, words, detail: nil)
        } else { try await taken { try await self.engine.invoke(wanted.action, on: wanted.resource, wanted.arguments.object ?? [:]) } }
        toldPieces[chat]?[item] = nil; await saySeen(told.id, by: wanted.id)
    }
}
