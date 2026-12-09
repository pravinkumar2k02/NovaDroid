namespace NovaDroid.Core;

/// <summary>An expected failure with a message a person can act on.</summary>
public sealed class NovaDroidException(string message, string? suggestion = null, Exception? inner = null)
    : Exception(message, inner)
{
    public string? Suggestion { get; } = suggestion;

    public string FullMessage => Suggestion is null ? Message : $"{Message}\n\n{Suggestion}";
}
