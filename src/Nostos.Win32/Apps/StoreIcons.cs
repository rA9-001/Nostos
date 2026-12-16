using System.Text.Json;

namespace Nostos.Win32.Apps;

/// <summary>
/// The Microsoft Store's logo for an app, by its Store id, kept in a folder so it is asked for once.
///
/// For an app that is not installed there is nothing on this PC to draw: the artwork lives in the
/// package, and the package is gone. The Store's catalogue has the same artwork, and one request
/// answers for every id at once. It carries only the ids and a market; nothing about this PC.
///
/// Every failure (offline, an id the catalogue does not know, a file that will not write) leaves
/// that app without a logo, which the window draws as its initial. Nothing here is worth an error.
/// </summary>
public static class StoreIcons
{
    private const string Catalogue = "https://displaycatalog.mp.microsoft.com/v7.0/products?market=US&languages=en-US&bigIds=";

    /// <summary>
    /// Where a desktop program in the Store is described. Its id starts with XP, and the catalogue
    /// above does not know those: Teams is one. This is the service winget's Store source reads.
    /// </summary>
    private const string DesktopProduct = "https://storeedgefd.dsx.mp.microsoft.com/v9.0/products/{0}?market=US&locale=en-us&deviceFamily=Windows.Desktop";

    /// <summary>How long a kept logo is trusted before it is asked for again.</summary>
    private static readonly TimeSpan KeepFor = TimeSpan.FromDays(60);

    private static readonly HttpClient Http = new() { Timeout = TimeSpan.FromSeconds(20) };

    /// <summary>The logo file for each id that has one, fetching those not already kept.</summary>
    public static async Task<IReadOnlyDictionary<string, string>> FetchAsync(
        IReadOnlyCollection<string> ids, string folder, CancellationToken ct = default)
    {
        var found = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        var wanted = new List<string>();
        foreach (var id in ids.Where(IsId).Distinct(StringComparer.OrdinalIgnoreCase))
        {
            var file = Path.Combine(folder, id + ".png");
            if (File.Exists(file) && DateTime.UtcNow - File.GetLastWriteTimeUtc(file) < KeepFor)
                found[id] = file;
            else
                wanted.Add(id);
        }

        if (wanted.Count == 0)
            return found;

        try
        {
            Directory.CreateDirectory(folder);
            var urls = new List<(string Id, string Url)>();
            var apps = wanted.Where(id => !IsDesktop(id)).ToList();
            if (apps.Count > 0)
                urls.AddRange(LogoUrls(await Http.GetStringAsync(Catalogue + string.Join(',', apps), ct).ConfigureAwait(false)));

            foreach (var id in wanted.Where(IsDesktop))
            {
                try
                {
                    var json = await Http.GetStringAsync(string.Format(System.Globalization.CultureInfo.InvariantCulture, DesktopProduct, id), ct)
                        .ConfigureAwait(false);
                    if (DesktopLogoUrl(json) is { } url)
                        urls.Add((id, url));
                }
                catch (Exception e) when (e is HttpRequestException or TaskCanceledException or JsonException)
                {
                    // That one stays an initial.
                }
            }

            foreach (var (id, url) in urls)
            {
                if (!wanted.Contains(id, StringComparer.OrdinalIgnoreCase))
                    continue;

                try
                {
                    var bytes = await Http.GetByteArrayAsync(url, ct).ConfigureAwait(false);
                    var file = Path.Combine(folder, id.ToUpperInvariant() + ".png");
                    var part = file + ".part";
                    await File.WriteAllBytesAsync(part, bytes, ct).ConfigureAwait(false);
                    File.Move(part, file, overwrite: true);
                    found[id] = file;
                }
                catch (Exception e) when (e is HttpRequestException or IOException or UnauthorizedAccessException
                                              or TaskCanceledException)
                {
                    // That one stays an initial.
                }
            }
        }
        catch (Exception e) when (e is HttpRequestException or IOException or UnauthorizedAccessException
                                      or TaskCanceledException or JsonException)
        {
            // Offline, or the catalogue answered with something else: keep what was kept.
            foreach (var id in wanted)
            {
                var stale = Path.Combine(folder, id + ".png");
                if (File.Exists(stale))
                    found[id] = stale;
            }
        }

        return found;
    }

    /// <summary>
    /// The logo to use for each product in a catalogue answer.
    ///
    /// The images are listed by purpose. "Logo" is the app's icon, at 50 to 300 pixels; the
    /// smallest that is still at least 64 is drawn at 28 without going soft. A product without one
    /// falls back to a square "Tile", which is the same icon on its tile colour.
    /// </summary>
    public static IEnumerable<(string Id, string Url)> LogoUrls(string json)
    {
        using var document = JsonDocument.Parse(json);
        if (!document.RootElement.TryGetProperty("Products", out var products) || products.ValueKind != JsonValueKind.Array)
            yield break;

        var result = new List<(string, string)>();
        foreach (var product in products.EnumerateArray())
        {
            if (!product.TryGetProperty("ProductId", out var idElement) || idElement.GetString() is not { } id
                || !product.TryGetProperty("LocalizedProperties", out var localized)
                || localized.ValueKind != JsonValueKind.Array || localized.GetArrayLength() == 0
                || !localized[0].TryGetProperty("Images", out var images) || images.ValueKind != JsonValueKind.Array)
            {
                continue;
            }

            var candidates = images.EnumerateArray()
                .Select(i => (
                    Purpose: i.TryGetProperty("ImagePurpose", out var p) ? p.GetString() : null,
                    Width: i.TryGetProperty("Width", out var w) && w.TryGetInt32(out var wv) ? wv : 0,
                    Height: i.TryGetProperty("Height", out var h) && h.TryGetInt32(out var hv) ? hv : 0,
                    Uri: i.TryGetProperty("Uri", out var u) ? u.GetString() : null))
                .Where(i => i.Uri is not null && i.Width == i.Height && i.Width > 0)
                .ToList();

            var pick = Best(candidates.Where(i => i.Purpose == "Logo")) ?? Best(candidates.Where(i => i.Purpose == "Tile"));
            if (pick is { } uri)
                result.Add((id, uri.StartsWith("//", StringComparison.Ordinal) ? "https:" + uri : uri));
        }

        foreach (var item in result)
            yield return item;

        static string? Best(IEnumerable<(string? Purpose, int Width, int Height, string? Uri)> images)
        {
            var list = images.ToList();
            return (list.Where(i => i.Width >= 64).OrderBy(i => i.Width).FirstOrDefault().Uri)
                   ?? list.OrderByDescending(i => i.Width).FirstOrDefault().Uri;
        }
    }

    private static bool IsDesktop(string id) => id.StartsWith("XP", StringComparison.OrdinalIgnoreCase);

    /// <summary>
    /// The logo of a desktop program, from the Store's description of it. It comes at full size
    /// from an image service that scales on request, so it is asked for at 128 pixels.
    /// </summary>
    public static string? DesktopLogoUrl(string json)
    {
        using var document = JsonDocument.Parse(json);
        if (!document.RootElement.TryGetProperty("Payload", out var payload)
            || !payload.TryGetProperty("Images", out var images) || images.ValueKind != JsonValueKind.Array)
        {
            return null;
        }

        foreach (var image in images.EnumerateArray())
        {
            if (image.TryGetProperty("ImageType", out var type) && type.GetString() == "logo"
                && image.TryGetProperty("Url", out var url) && url.GetString() is { } address
                && address.StartsWith("https://", StringComparison.OrdinalIgnoreCase))
            {
                return address.Replace("format=source", "format=png", StringComparison.Ordinal)
                       + (address.Contains("images-eds", StringComparison.Ordinal) ? "&w=128&h=128" : "");
            }
        }

        return null;
    }

    /// <summary>A Store id: letters and digits only, so nothing else ends up in the request or a file name.</summary>
    private static bool IsId(string id) => id.Length is >= 9 and <= 16 && id.All(char.IsAsciiLetterOrDigit);
}
