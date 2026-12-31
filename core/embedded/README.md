# Embedded Worklet

Embed a single Worker Host slot in a trusted app on a phone or desktop. It uses the
same Worker Host RPCs, placement, Attempt leases and enrollment records as a normal
Worklet. This adapter supports pure local inference. It has no general command
runner, external tools, Workspace, Volume or native memory. The host app supplies
the harness and decides when the OS allows it to run.

## Build

Use Go 1.26, a C compiler and protoc. Set PROTOC to an executable path if needed.
The build generates Go bindings from this checkout. The iOS target requires Xcode
on Apple Silicon.

```sh
bash build.sh test
bash build.sh desktop
bash build.sh ios
```

The desktop build writes a shared library under build. The iOS build writes an
arm64 archive for a physical phone. Use the matching EmbeddedHost.h. In Swift,
import it from a bridging header and include [DeviceWorklet.swift](apple/DeviceWorklet.swift).
Keep one owner for the process-wide slot and serialize commands off the UI thread.

## Pairing

Set up a dedicated Tag with no tools, memory, workspace or model-specific harness.
Use a single placement label, either `device:phone` or `device:desktop`. Reserve
that label for the device class. Placement labels do not authenticate devices.
Use a separate Tag and credential per privacy boundary. Do not bind unrelated
Worker Hosts to the same Tag. Avoid all-Tag hosts for sensitive work.

An operator issues a single-use host Auth Key limited to the Tag. Transfer this
JSON privately, substituting the actual deployment origin, host name, Tag ID
and Auth Key. Use a trusted HTTPS origin. Root is empty for system trust, or
the deployment CA in PEM form. A Cloud owner can download the same file from
Worker Hosts. Never import a pairing from an untrusted sender.

```json
{"Endpoint":"https://deployment.example","Root":"","Kind":"phone","Label":"device:phone","Name":"phone-01","Tag":"local","Enrollment":"<single-use host key>","Expires":0}
```

Zero expiry enables persistent enrollment only for a typed device on deployment
TLS. The bootstrap key still expires on the Control Plane. Positive values are
Unix seconds. TransportToken and client certificates belong to temporary
development fixtures. The HTTPS client supports deployment WebSocket tunnels
and direct TLS gRPC. It never substitutes an insecure network endpoint.

Store the pairing and its sibling .journal in app-private storage, excluded
from backups. The journal contains the device-generated credential, enrollment
operation and pending lease. Reopen with the identical file bytes. A mismatched
or older unbound journal requires fresh pairing. Never copy a journal between
devices. Revoke the host on the Control Plane before removing both files.

## App contract

STEmbeddedStep takes a UTF-8 JSON object with Cmd. Release every returned JSON
string with STEmbeddedFree. Check for error before using value. The Swift actor
wraps these commands.

1. Call `open` with Path, an Inputs list of opaque handles and an Outputs list
   of allowed result labels. Typed devices accept up to 1,024 entries in each
   list, each 1–96 ASCII letters, digits, underscores or hyphens. An example input is
   `task-42`. Keep the underlying text in the app. A successful open establishes
   enrollment even when no capacity is advertised.
2. Pass Availability to open and every `next`. Active, PowerOK, ThermalOK and
   ModelReady must all be true. Call `availability` on lifecycle changes. Only
   aggregate capacity reaches the deployment. An empty next value means there
   is no work to process. A claim can block, so leave enough execution time.
3. Resolve the returned handle locally. Use a native model directly and call
   `renew` every few seconds during longer work, or set LocalModel on open,
   for example `{"Port":8080,"Model":"local","MaxTokens":128}`, and call
   `infer` with Prompt. The latter renews automatically for up to 90 seconds.
   It posts a non-streaming request to /v1/chat/completions on IPv4 loopback.
   Use only a trusted, app-controlled inference service without external tools,
   logging or cloud fallback. The adapter does not start or authenticate that
   service. Prefer in-process inference when other local processes are untrusted.
4. Validate the local answer and call `finish` with one approved Value. Raw
   answers stay inside the app. The Control Plane stores the handle and result
   label. Never put personal content in either one.
5. Call `close` before stopping. On errors, stop work and reconcile with the
   same journal. Do not resubmit. Reclaim is safe only when the prior process
   has stopped and the computation has no external effects. A missing lease,
   foreign Attempt, unexpected grant or changed pairing fails closed.

The app owns its execution window. This library neither schedules a background
wake nor promises continuous service on a suspended phone. Use a separately
authorized Tag for heavier work. A private input must stay local even when the
device is unavailable.


## Swift example

The app can use a different model without changing its pairing. For a local
server, supply the inference configuration only at open. Call this function in
an execution window with time to complete a claim. The closures belong to the
app. They resolve private data, show any local answer and choose an allowed
status. Use the same journal after a transport failure.

```swift
import Foundation

@available(iOS 15.0, macOS 12.0, *)
func work(pairing: URL, model: DeviceWorklet.LocalModel,
          availability: () -> DeviceWorklet.Availability,
          input: (String) -> String, status: (String) -> String) async throws {
    let host = DeviceWorklet.shared
    try await host.open(pairing: pairing, handles: ["task-42"],
                        outputs: ["done", "delegate"],
                        availability: availability(), server: model)
    do {
        if let handle = try await host.next(availability()) {
            let answer = try await host.infer(input(handle))
            try await host.finish(label: status(answer))
        }
    } catch {
        try? await host.close()
        throw error
    }
    try await host.close()
}
```
