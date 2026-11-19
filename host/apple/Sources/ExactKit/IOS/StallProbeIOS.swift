#if os(iOS)
import Darwin
import QuartzCore
import UIKit

/// Diagnostic only: main-thread stalls with sampled main backtraces, and the
/// display link's ticks after the app returns, written to the sheet trace.
enum StallProbe {
    private static var started = false
    private static let lock = NSLock()
    nonisolated(unsafe) private static var pingSent = 0.0
    nonisolated(unsafe) private static var waiting = false
    private static let capacity = 96
    nonisolated(unsafe) private static let frames = UnsafeMutablePointer<UInt>.allocate(capacity: capacity)

    static func start() {
        guard !started else { return }
        started = true
        precondition(Foundation.Thread.isMainThread)
        let main = mach_thread_self()
        let thread = Foundation.Thread {
            var stallStart = 0.0
            var samples = 0
            while true {
                usleep(20_000)
                let now = CACurrentMediaTime()
                lock.lock()
                let isWaiting = waiting
                let sent = pingSent
                if !isWaiting { waiting = true; pingSent = now }
                lock.unlock()
                if !isWaiting {
                    if stallStart != 0 {
                        SheetTrace.note(String(format: "stall ended after %.0f ms (%d samples)", (now - stallStart) * 1000, samples))
                        stallStart = 0
                        samples = 0
                    }
                    DispatchQueue.main.async {
                        lock.lock(); waiting = false; lock.unlock()
                    }
                    continue
                }
                let late = now - sent
                guard late > 0.25 else { continue }
                if stallStart == 0 { stallStart = sent }
                guard samples < 40, Int(late * 1000) / 100 > samples else { continue }
                samples += 1
                let n = sample(main)
                var lines: [String] = []
                for i in 0..<n { lines.append(symbol(frames[i])) }
                SheetTrace.note(String(format: "stall %.0f ms app=%@ main: ", late * 1000, appState()) + lines.joined(separator: " | "))
            }
        }
        thread.name = "exact.stall-probe"
        thread.qualityOfService = .userInteractive
        thread.start()

        for (name, edge) in [(UIApplication.willEnterForegroundNotification, "willEnterForeground"),
                             (UIApplication.didEnterBackgroundNotification, "didEnterBackground")] {
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { _ in Ticks.watch(edge) }
        }
    }

    static func appState() -> String {
        guard Thread.isMainThread else { return "?" }
        return "\(UIApplication.shared.applicationState.rawValue)"
    }

    /// Main's return addresses by its frame pointers. Nothing allocates while
    /// main is suspended: it may hold the allocator's lock.
    private static func sample(_ thread: thread_t) -> Int {
        #if arch(arm64)
        guard thread_suspend(thread) == KERN_SUCCESS else { return 0 }
        defer { thread_resume(thread) }
        var state = arm_thread_state64_t()
        var count = mach_msg_type_number_t(MemoryLayout<arm_thread_state64_t>.size / MemoryLayout<natural_t>.size)
        let kr = withUnsafeMutablePointer(to: &state) {
            $0.withMemoryRebound(to: natural_t.self, capacity: Int(count)) { thread_get_state(thread, ARM_THREAD_STATE64, $0, &count) }
        }
        guard kr == KERN_SUCCESS else { return 0 }
        let mask: UInt = 0x0000_000F_FFFF_FFFF
        frames[0] = UInt(state.__pc) & mask
        frames[1] = UInt(state.__lr) & mask
        var n = 2
        var fp = UInt(state.__fp)
        var pair: (UInt, UInt) = (0, 0)
        while n < capacity, fp != 0, fp & 7 == 0 {
            var size: vm_size_t = 0
            let read = withUnsafeMutablePointer(to: &pair) {
                vm_read_overwrite(mach_task_self_, vm_address_t(fp), vm_size_t(16), vm_address_t(UInt(bitPattern: $0)), &size)
            }
            guard read == KERN_SUCCESS else { break }
            let ret = pair.1 & mask
            if ret == 0 { break }
            frames[n] = ret
            n += 1
            if pair.0 <= fp { break }
            fp = pair.0
        }
        return n
        #else
        return 0
        #endif
    }

    private static func symbol(_ address: UInt) -> String {
        var info = Dl_info()
        guard dladdr(UnsafeRawPointer(bitPattern: address), &info) != 0, let fname = info.dli_fname else { return String(format: "0x%lx", address) }
        let image = (String(cString: fname) as NSString).lastPathComponent
        let offset = address - UInt(bitPattern: info.dli_fbase)
        let name = info.dli_sname.map { String(cString: $0) } ?? "?"
        return String(format: "%@+0x%lx %@", image, offset, name)
    }

    /// The display link's first ticks and any long gap for 5 s after an edge,
    /// with the key window's state.
    final class Ticks: NSObject {
        nonisolated(unsafe) private static var current: Ticks?
        private var link: CADisplayLink?
        private let edge: String
        private let began = CACurrentMediaTime()
        private var last = 0.0
        private var count = 0
        init(_ edge: String) { self.edge = edge }

        static func watch(_ edge: String) {
            current?.link?.invalidate()
            let t = Ticks(edge)
            current = t
            let link = CADisplayLink(target: t, selector: #selector(tick(_:)))
            t.link = link
            link.add(to: .main, forMode: .common)
            CATransaction.begin()
            CATransaction.setCompletionBlock { SheetTrace.note(String(format: "%@ ticks: first commit completion +%.0f ms", edge, (CACurrentMediaTime() - t.began) * 1000)) }
            CATransaction.commit()
        }

        @objc func tick(_ link: CADisplayLink) {
            let now = CACurrentMediaTime()
            count += 1
            let gap = last == 0 ? 0 : now - last
            if count <= 3 || gap > 0.05 {
                let window = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first
                let scene = window?.windowScene
                SheetTrace.note(String(format: "%@ tick %d +%.0f ms gap %.0f ms app=%d scene=%d window hidden=%@ layer hidden=%@ alpha=%.2f style=%d",
                                       edge, count, (now - began) * 1000, gap * 1000, UIApplication.shared.applicationState.rawValue,
                                       scene?.activationState.rawValue ?? -9, String(window?.isHidden ?? true), String(window?.layer.isHidden ?? true),
                                       window?.alpha ?? -1, window?.traitCollection.userInterfaceStyle.rawValue ?? -1))
            }
            last = now
            if now - began > 5 {
                SheetTrace.note(String(format: "%@ ticks: %d in %.0f ms", edge, count, (now - began) * 1000))
                link.invalidate()
                if Ticks.current === self { Ticks.current = nil }
            }
        }
    }
}
#endif
