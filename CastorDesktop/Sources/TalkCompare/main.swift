// Developer-only: runs the conversation, install and settings code on made-up
// input and prints one hash per step. The driver (phase5_compare.py) runs it
// with every Rust module off and with the chosen modules on, then compares.
//
//   talk-compare text FROM TO [TOKENIZER.json]
//   talk-compare install FROM TO
//   talk-compare local FROM TO PORT          (fake_local.py listens on PORT)
//
// Build with -Xswiftc -DCASTOR_PHASE5_EXTRACT once PackageZIP.extract exists.
// TALK_SHOW=1 prints the whole result instead of its hash.
import ArilsCore
import Foundation

let arguments = CommandLine.arguments
guard arguments.count >= 4, let low = Int(arguments[2]), let high = Int(arguments[3]) else {
    print("usage: talk-compare text|install|local FROM TO [TOKENIZER.json|PORT]"); exit(2)
}
setvbuf(stdout, nil, _IOLBF, 0)
switch arguments[1] {
case "text": try runText(low..<high, tokenizer: arguments.count > 4 ? arguments[4] : nil)
case "install": try await runInstall(low..<high)
case "local": try await runLocal(low..<high, port: Int(arguments[4])!)
default: exit(2)
}
RustCoreActivity.reportToStandardError()
for (name, count) in seen.sorted(by: { $0.key < $1.key }) { FileHandle.standardError.write(Data("seen \(name)=\(count)\n".utf8)) }
