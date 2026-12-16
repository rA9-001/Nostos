using System.Text.Json.Nodes;
using Nostos.Core.Abstractions;
using Nostos.Win32.Network;

namespace Nostos.Tweaks.Native;

/// <summary>
/// Points the PC's Ethernet and Wi-Fi adapters at one public DNS provider, IPv4 and IPv6.
///
/// Offered by the Network page only when it measured that provider answering clearly faster
/// than the current server, and never over a DNS server on the home network that is not the
/// router (a Pi-hole, a company's): that one is there on purpose.
///
/// Revert puts back exactly what each adapter had, which for most PCs is nothing: "take DNS from
/// the router". Adapters are the ones connected at apply time; one plugged in later keeps its own.
/// </summary>
public sealed class DnsProviderTweak : ITweak
{
    private readonly string _v4;
    private readonly string _v6;

    private DnsProviderTweak(string id, string name, string v4, string v6, string extra)
    {
        _v4 = v4;
        _v6 = v6;
        Metadata = new TweakMetadata
        {
            Id = id,
            Title = $"Use {name} DNS",
            Summary = $"Sets the DNS servers of your Ethernet and Wi-Fi adapters to {name} ({v4.Replace(",", ", ")}). DNS turns a site's name into its address before anything else can happen, so a faster server makes every new connection start sooner. {extra}",
            Category = TweakCategories.Ping,
            Scope = TweakScope.Machine,
            Lifetime = TweakLifetime.Persistent,
            Risk = Risk.Safe,
            Evidence = Evidence.Plausible,
            RequiresReboot = false,
            RequiresElevation = true,
            Tags = ["network", "dns"],
        };
    }

    public static IEnumerable<DnsProviderTweak> All()
    {
        yield return new("network.dns-cloudflare", "Cloudflare", "1.1.1.1,1.0.0.1",
            "2606:4700:4700::1111,2606:4700:4700::1001",
            "Cloudflare does not keep logs that identify you for more than a day.");
        yield return new("network.dns-google", "Google", "8.8.8.8,8.8.4.4",
            "2001:4860:4860::8888,2001:4860:4860::8844",
            "Google keeps temporary logs with your address for a day or two.");
        yield return new("network.dns-quad9", "Quad9", "9.9.9.9,149.112.112.112",
            "2620:fe::fe,2620:fe::9",
            "Quad9 blocks sites known to spread malware and keeps no logs of your address.");
    }

    public TweakMetadata Metadata { get; }

    private static IReadOnlyList<string> Adapters() => [.. DnsServers.PhysicalUp().Select(n => n.Id)];

    public Task<Applicability> CheckApplicabilityAsync(TweakContext context, CancellationToken ct = default)
        => Task.FromResult(Adapters().Count == 0
            ? Applicability.No("notapplicable.noadapter", "no Ethernet or Wi-Fi adapter is connected")
            : Applicability.Applicable);

    public Task<TweakState> ReadAsync(TweakContext context, CancellationToken ct = default)
    {
        var adapters = Adapters();
        if (adapters.Count == 0)
            return Task.FromResult(TweakState.Unknown("no Ethernet or Wi-Fi adapter is connected"));

        var set = adapters.Count(a => DnsServers.ReadStatic(a, ipv6: false) == _v4);
        return Task.FromResult(new TweakState(set == adapters.Count, $"{set} of {adapters.Count} adapter(s) use it"));
    }

    public Task<TweakSnapshot> CaptureAsync(TweakContext context, CancellationToken ct = default)
    {
        var adapters = new JsonArray();
        foreach (var id in Adapters())
        {
            adapters.Add((JsonNode)new JsonObject
            {
                ["id"] = id,
                ["v4"] = DnsServers.ReadStatic(id, ipv6: false),
                ["v6"] = DnsServers.ReadStatic(id, ipv6: true),
            });
        }

        return Task.FromResult(TweakSnapshot.Create(Metadata.Id, new JsonObject { ["adapters"] = adapters }));
    }

    public Task ApplyAsync(TweakContext context, CancellationToken ct = default)
    {
        foreach (var id in Adapters())
        {
            DnsServers.Set(id, ipv6: false, _v4);
            DnsServers.Set(id, ipv6: true, _v6);
            context.Log.Debug($"{Metadata.Id}: {id} -> {_v4}");
        }

        DnsServers.FlushCache();
        return Task.CompletedTask;
    }

    public Task RevertAsync(TweakSnapshot snapshot, TweakContext context, CancellationToken ct = default)
    {
        if (snapshot.Data["adapters"] is not JsonArray adapters)
            throw new InvalidDataException($"{Metadata.Id}: snapshot has no 'adapters' array.");

        Exception? first = null;
        foreach (var node in adapters.OfType<JsonObject>())
        {
            var id = node["id"]?.GetValue<string>();
            if (id is null || !Guid.TryParse(id, out _))
                continue;

            try
            {
                DnsServers.Set(id, ipv6: false, Servers(node["v4"]));
                DnsServers.Set(id, ipv6: true, Servers(node["v6"]));
            }
            catch (Exception e) when (e is System.ComponentModel.Win32Exception)
            {
                // An adapter that has since been removed has nothing left to put back.
                first ??= e;
                context.Log.Error($"{Metadata.Id}: could not restore DNS on {id}", e);
            }
        }

        DnsServers.FlushCache();
        if (first is not null && Adapters().Count > 0)
            throw first;
        return Task.CompletedTask;
    }

    /// <summary>A journal is data: only addresses go back, nothing else.</summary>
    private static string Servers(JsonNode? node)
    {
        var text = node?.GetValue<string>() ?? "";
        var parts = text.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
        return string.Join(',', parts.Where(p => System.Net.IPAddress.TryParse(p, out _)));
    }

    public async Task<bool> VerifyAsync(TweakContext context, CancellationToken ct = default)
        => (await ReadAsync(context, ct).ConfigureAwait(false)).IsApplied;
}
