using CodeShield.Abstractions;
using CodeShield.Workers;

namespace CodeShield.Rust;

public sealed class RustAnalyzer(RustLocation location, ICorrectnessSelection correctness) : WorkerLanguageAnalyzer(correctness), IBuildOutputClassifier
{
    public RustAnalyzer() : this(RustLocation.Discover(), CorrectnessCatalog.Pinned)
    {
    }

    public override string Language => Languages.Rust;

    public bool IsBuildOutput(string snapshotRoot, string repoRelativePath)
    {
        var root = Path.GetFullPath(snapshotRoot);
        var directory = Path.GetDirectoryName(Path.Combine(root, repoRelativePath));
        while (directory is not null && !string.Equals(directory, root, StringComparison.OrdinalIgnoreCase))
        {
            if (File.Exists(Path.Combine(directory, ".rustc_info.json")))
            {
                return true;
            }

            directory = Path.GetDirectoryName(directory);
        }

        return false;
    }

    public override bool IsSource(string repoRelativePath) =>
        repoRelativePath.EndsWith(".rs", StringComparison.OrdinalIgnoreCase);

    public override bool IsConfiguration(string repoRelativePath)
    {
        var path = repoRelativePath.Replace('\\', '/');
        var name = path[(path.LastIndexOf('/') + 1)..];
        return name is "Cargo.toml" or "Cargo.lock" or "rust-toolchain" or "rust-toolchain.toml"
            || path is ".cargo/config" or ".cargo/config.toml"
            || path.EndsWith("/.cargo/config", StringComparison.Ordinal)
            || path.EndsWith("/.cargo/config.toml", StringComparison.Ordinal);
    }

    public async Task<(Dictionary<string, string>? Result, Reason? Failure)> VersionAsync(CancellationToken cancellationToken)
    {
        var response = await CallAsync<Dictionary<string, string>>(new { protocol = Protocol, command = "version" }, cancellationToken).ConfigureAwait(false);
        if (response.Result is { } versions
            && (versions.GetValueOrDefault("rustWorkerProtocol") != Protocol.ToString(System.Globalization.CultureInfo.InvariantCulture)
                || versions.GetValueOrDefault("rustWorkerRuntime") != RustLocation.RuntimeId
                || versions.GetValueOrDefault("syn") is not { Length: > 0 }))
        {
            return (null, WorkerCall.Missing("The Rust helper protocol, architecture or parser metadata is incompatible. Reinstall CodeShield."));
        }

        return response;
    }

    protected override (WorkerCommand? Command, Reason? Failure) ResolveCommand()
    {
        if (location.Executable is null || !File.Exists(location.Executable))
        {
            return (null, WorkerCall.Missing($"The CodeShield Rust helper for {RustLocation.RuntimeId} was not found. Reinstall CodeShield or set {RustLocation.WorkerVariable}."));
        }

        try
        {
            if (location.IsBundled && !OperatingSystem.IsWindows())
            {
                var mode = File.GetUnixFileMode(location.Executable);
                if (!mode.HasFlag(UnixFileMode.UserExecute))
                {
                    File.SetUnixFileMode(location.Executable, mode | UnixFileMode.UserExecute);
                }
            }
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            return (null, WorkerCall.Missing($"Cannot make the bundled Rust helper executable: {exception.Message}"));
        }

        return (new WorkerCommand("Rust helper", "CodeShield Rust helper", location.Executable, [])
            {
                ClassifyFailure = run => run.ExitCode == 3 ? WorkerCall.Missing(run.Error.Trim()) : null,
            }, null);
    }
}
