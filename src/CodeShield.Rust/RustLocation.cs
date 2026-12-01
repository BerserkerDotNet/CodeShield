using System.Runtime.InteropServices;

namespace CodeShield.Rust;

public sealed record RustLocation(string? Executable, bool IsBundled = false)
{
    public const string WorkerVariable = "CODESHIELD_RUST_WORKER";

    public static string RuntimeId =>
        $"{(OperatingSystem.IsWindows() ? "win" : OperatingSystem.IsMacOS() ? "osx" : "linux")}-{RuntimeInformation.ProcessArchitecture.ToString().ToLowerInvariant()}";

    public static string FileName => OperatingSystem.IsWindows() ? "codeshield-rust-worker.exe" : "codeshield-rust-worker";

    public static RustLocation Discover()
    {
        if (Environment.GetEnvironmentVariable(WorkerVariable) is { Length: > 0 } configured)
        {
            return new(configured);
        }

        for (var directory = new DirectoryInfo(AppContext.BaseDirectory); directory is not null; directory = directory.Parent)
        {
            foreach (var relative in new[]
            {
                Path.Combine("rust-worker", "bin", RuntimeId, FileName),
                Path.Combine("rust-worker", "target", "release", FileName),
                Path.Combine("rust-worker", "target", "debug", FileName),
            })
            {
                var candidate = Path.Combine(directory.FullName, relative);
                if (File.Exists(candidate))
                {
                    return new(candidate, IsBundled: true);
                }
            }
        }

        return new(Executable: null);
    }
}
