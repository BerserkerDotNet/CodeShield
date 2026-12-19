using CodeShield.Abstractions;

namespace CodeShield.Core.Scope;

/// <summary>Classifies repository paths using the registered language adapters.</summary>
public sealed class SupportedFiles(IEnumerable<ILanguageAnalyzer> analyzers)
{
    public const string ArchitectureConfig = ".quality-architecture.json";
    public const string CodeShieldConfig = ".codeshield.json";

    private readonly IReadOnlyList<ILanguageAnalyzer> _analyzers = [.. analyzers];

    public IReadOnlyList<ILanguageAnalyzer> Analyzers => _analyzers;

    public bool IsSource(string path) => _analyzers.Any(analyzer => analyzer.IsSource(path));

    public bool IsConfiguration(string path) =>
        path == ArchitectureConfig || IsCodeShieldConfig(path)
        || _analyzers.Any(analyzer => analyzer.IsConfiguration(path));

    public static bool IsCodeShieldConfig(string path) =>
        path == CodeShieldConfig || path.EndsWith("/" + CodeShieldConfig, StringComparison.Ordinal);

    public bool IsRelevant(string path) => IsSource(path) || IsConfiguration(path);

    public bool IsBuildOutput(string root, string path) =>
        _analyzers.OfType<IBuildOutputClassifier>().Any(classifier => classifier.IsBuildOutput(root, path));

    public string? LanguageOf(string path) =>
        _analyzers.FirstOrDefault(analyzer => analyzer.IsSource(path))?.Language;
}
