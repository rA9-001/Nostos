using System.Text.Json.Nodes;
using Nostos.Core.Abstractions;
using Nostos.Win32.Network;
using Nostos.Win32.Services;

namespace Nostos.Tweaks.Native;

/// <summary>
/// Removes TCP registry values that tuning tools wrote for Windows XP: a fixed window size, a
/// fixed packet lifetime, selective acknowledgements turned off, path MTU discovery turned off.
///
/// None of them exists on a clean install. Since Vista, Windows sizes the window itself, and
/// a value that pins it only ever pins it lower than a modern line needs. Removing them is
/// going back to Windows' defaults, and each removed value is captured so History can put it
/// back exactly.
/// </summary>
public sealed class LegacyTcpCleanupTweak : ITweak
{
    public TweakMetadata Metadata { get; } = new()
    {
        Id = "network.legacy-tcp-cleanup",
        Title = "Remove old TCP tuning values",
        Summary = "Deletes TcpWindowSize, GlobalMaxTcpWindowSize, DefaultTTL, SackOpts, TcpMaxDupAcks and a disabled EnablePMTUDiscovery from the TCP settings, where tuning tools for Windows XP put them. Windows has managed all of these itself since Vista, and a value pinned by hand is only ever worse on a modern line.",
        Category = TweakCategories.Ping,
        Scope = TweakScope.Machine,
        Lifetime = TweakLifetime.Persistent,
        // Back to Windows' defaults, but only visible after a restart, so rated as anything else
        // that needs one is.
        Risk = Risk.Moderate,
        Evidence = Evidence.Plausible,
        // The TCP driver reads these when it starts.
        RequiresReboot = true,
        RequiresElevation = true,
        Tags = ["network", "tcp", "cleanup"],
    };

    private static RegistryValueRef Ref(string name) => new("HKLM", TcpStack.ParametersKey, name);

    public Task<Applicability> CheckApplicabilityAsync(TweakContext context, CancellationToken ct = default)
        => Task.FromResult(Applicability.Applicable);

    public Task<TweakState> ReadAsync(TweakContext context, CancellationToken ct = default)
    {
        var present = TcpStack.LegacyPresent();
        return Task.FromResult(new TweakState(
            present.Count == 0,
            present.Count == 0 ? "none present" : string.Join(", ", present)));
    }

    public Task<TweakSnapshot> CaptureAsync(TweakContext context, CancellationToken ct = default)
    {
        var captured = new JsonArray();
        foreach (var name in TcpStack.LegacyPresent())
            captured.Add((JsonNode?)RegistryAccess.Capture(Ref(name)));

        return Task.FromResult(TweakSnapshot.Create(Metadata.Id, new JsonObject { ["values"] = captured }));
    }

    public Task ApplyAsync(TweakContext context, CancellationToken ct = default)
    {
        foreach (var name in TcpStack.LegacyPresent())
        {
            RegistryAccess.DeleteValue(Ref(name));
            context.Log.Debug($"{Metadata.Id}: deleted {name}");
        }

        TcpStack.Invalidate();
        return Task.CompletedTask;
    }

    public Task RevertAsync(TweakSnapshot snapshot, TweakContext context, CancellationToken ct = default)
    {
        if (snapshot.Data["values"] is not JsonArray values)
            throw new InvalidDataException($"{Metadata.Id}: snapshot has no 'values' array.");

        foreach (var entry in values.OfType<JsonObject>())
            RegistryAccess.Restore(entry);

        TcpStack.Invalidate();
        return Task.CompletedTask;
    }

    public async Task<bool> VerifyAsync(TweakContext context, CancellationToken ct = default)
        => (await ReadAsync(context, ct).ConfigureAwait(false)).IsApplied;
}
