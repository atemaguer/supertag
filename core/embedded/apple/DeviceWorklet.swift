import Foundation

/// Link EmbeddedHost.a on iOS or EmbeddedHost.dylib on macOS and import the
/// generated EmbeddedHost.h in the app's bridging header. Use off the main actor.
@available(iOS 15.0, macOS 12.0, *)
public actor DeviceWorklet {
    public static let shared = DeviceWorklet()
    private init() {}

    public struct LocalModel: Sendable {
        public let port: UInt16
        public let model: String
        public let maxTokens: Int

        public init(port: UInt16, model: String, maxTokens: Int) {
            self.port = port
            self.model = model
            self.maxTokens = maxTokens
        }
    }

    public struct Availability: Sendable {
        public let active: Bool
        public let powerOK: Bool
        public let modelReady: Bool

        /// Supply current execution permission and the app's own battery policy.
        /// A background wake grants time to run only while the OS permits it.
        public init(active: Bool, powerOK: Bool, modelReady: Bool) {
            self.active = active
            self.powerOK = powerOK
            self.modelReady = modelReady
        }

        fileprivate var sample: [String: Bool] {
            let process = ProcessInfo.processInfo
            let thermal = process.thermalState
            return ["Active": active, "PowerOK": powerOK && !process.isLowPowerModeEnabled,
                    "ModelReady": modelReady, "ThermalOK": thermal == .nominal || thermal == .fair]
        }
    }

    public enum Failure: Error {
        case invalidPairing, invalidResponse, operationFailed(String)
    }

    @discardableResult
    private func step(_ command: String, _ fields: [String: Any] = [:]) throws -> String {
        var args = fields
        args["Cmd"] = command
        let bytes = try JSONSerialization.data(withJSONObject: args)
        var buffer = String(decoding: bytes, as: UTF8.self).utf8CString
        guard let output = buffer.withUnsafeMutableBufferPointer({ STEmbeddedStep($0.baseAddress) })
        else { throw Failure.invalidResponse }
        defer { STEmbeddedFree(output) }
        let result = try JSONDecoder().decode([String: String].self, from: Data(String(cString: output).utf8))
        if let error = result["error"] { throw Failure.operationFailed(error) }
        guard let value = result["value"] else { throw Failure.invalidResponse }
        return value
    }

    public func open(pairing: URL, handles: [String], outputs: [String],
                     availability: Availability, server: LocalModel? = nil) throws {
        guard pairing.isFileURL else { throw Failure.invalidPairing }
        var args: [String: Any] = ["Path": pairing.path, "Inputs": handles, "Outputs": outputs,
                                    "Availability": availability.sample]
        if let server {
            args["LocalModel"] = ["Port": Int(server.port), "Model": server.model,
                                  "MaxTokens": server.maxTokens] as [String: Any]
        }
        try step("open", args)
    }

    public func update(_ availability: Availability) throws {
        try step("availability", ["Availability": availability.sample])
    }

    public func next(_ availability: Availability) throws -> String? {
        let handle = try step("next", ["Availability": availability.sample])
        return handle.isEmpty ? nil : handle
    }

    /// Only for an app-selected inference server. Native adapters can call
    /// their model directly, renewing while they work.
    public func infer(_ privatePrompt: String) throws -> String {
        try step("infer", ["Prompt": privatePrompt])
    }

    public func renew() throws { try step("renew") }
    public func finish(label: String) throws { try step("finish", ["Value": label]) }
    public func close() throws { try step("close") }
}
