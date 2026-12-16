using System.Diagnostics;
using System.Net;
using System.Net.NetworkInformation;
using System.Runtime.CompilerServices;
using Nostos.Core.SystemCheck;

namespace Nostos.Win32.Network;

/// <summary>
/// Download and upload speed against Cloudflare's speed-test servers, with ping measured the
/// whole time.
///
/// The speed is the lesser half. The point is the ping: how much it rises when the line is full.
/// That rise is bufferbloat -- the router or modem queueing packets instead of dropping them --
/// and it is the usual reason a game lags while someone else in the house watches a video. It
/// is measured the way the common bufferbloat tests measure it: ping at rest, then ping while
/// several connections download, then while they upload.
///
/// Uses data: about ten seconds of the line flat out each way, capped at 1.5 GB down.
/// </summary>
public static class SpeedTest
{
    public const string DownUrl = "https://speed.cloudflare.com/__down?bytes=";
    public const string UpUrl = "https://speed.cloudflare.com/__up";

    private static readonly TimeSpan Phase = TimeSpan.FromSeconds(9);
    private static readonly TimeSpan WarmUp = TimeSpan.FromSeconds(1.5);
    private const long DownCap = 1_500_000_000;
    private const int Streams = 6;

    private static readonly HttpClient Http = new(new SocketsHttpHandler
    {
        MaxConnectionsPerServer = Streams * 2,
        AutomaticDecompression = DecompressionMethods.None,
        PooledConnectionLifetime = TimeSpan.FromMinutes(1),
    })
    {
        Timeout = Timeout.InfiniteTimeSpan,
        DefaultRequestHeaders = { { "User-Agent", "Nostos" } },
    };

    /// <summary>The phases, for the page to say which one is running.</summary>
    public enum Step
    {
        Idle,
        Download,
        Upload,
    }

    public static async Task<SpeedTestResult> RunAsync(IProgress<Step>? progress, CancellationToken cancel)
    {
        progress?.Report(Step.Idle);
        var idle = await Task.Run(() => NetworkProbe.Pings(NetworkProbe.InternetTarget, 10), cancel).ConfigureAwait(false);

        progress?.Report(Step.Download);
        var (down, downPing) = await LoadedAsync(DownloadAsync, cancel).ConfigureAwait(false);

        progress?.Report(Step.Upload);
        var (up, upPing) = await LoadedAsync(UploadAsync, cancel).ConfigureAwait(false);

        var idleMs = idle.MedianMs ?? Math.Min(downPing, upPing);
        return new SpeedTestResult(down, up, idleMs, downPing, upPing);
    }

    /// <summary>One direction: the streams flat out for <see cref="Phase"/>, ping throughout. Mbit/s and median ping.</summary>
    private static async Task<(double Mbps, double PingMs)> LoadedAsync(
        Func<StrongBox<long>, CancellationToken, Task> worker, CancellationToken cancel)
    {
        using var stop = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        var bytes = new StrongBox<long>();
        var watch = Stopwatch.StartNew();
        long counted = 0;
        TimeSpan countedFrom = default;

        var workers = Enumerable.Range(0, Streams).Select(_ => worker(bytes, stop.Token)).ToArray();
        var pings = new List<double>();

        using (var ping = new Ping())
        {
            while (watch.Elapsed < Phase && !cancel.IsCancellationRequested)
            {
                if (countedFrom == default && watch.Elapsed >= WarmUp)
                {
                    // Speed is counted after the connections have ramped up, not from a cold start.
                    countedFrom = watch.Elapsed;
                    counted = Interlocked.Read(ref bytes.Value);
                }

                var started = watch.Elapsed;
                try
                {
                    var reply = await ping.SendPingAsync(IPAddress.Parse(NetworkProbe.InternetTarget), TimeSpan.FromSeconds(1), new byte[32], null, cancel).ConfigureAwait(false);
                    if (watch.Elapsed >= WarmUp)
                        pings.Add(reply.Status == IPStatus.Success ? Math.Max(reply.RoundtripTime, 0.5) : 1000);
                }
                catch (PingException)
                {
                }

                var spent = watch.Elapsed - started;
                if (spent < TimeSpan.FromMilliseconds(150))
                    await Task.Delay(TimeSpan.FromMilliseconds(150) - spent, cancel).ConfigureAwait(false);

                if (Interlocked.Read(ref bytes.Value) >= DownCap)
                    break;
            }
        }

        var elapsed = watch.Elapsed - countedFrom;
        var total = Interlocked.Read(ref bytes.Value) - counted;
        await stop.CancelAsync().ConfigureAwait(false);

        try
        {
            await Task.WhenAll(workers).ConfigureAwait(false);
        }
        catch (Exception e) when (e is OperationCanceledException or HttpRequestException or IOException)
        {
        }

        cancel.ThrowIfCancellationRequested();

        if (total <= 0 && pings.Count == 0)
            throw new HttpRequestException("The speed test server could not be reached.");

        pings.Sort();
        var mbps = elapsed > TimeSpan.Zero ? total * 8 / elapsed.TotalSeconds / 1_000_000 : 0;
        return (mbps, pings.Count == 0 ? 0 : pings[pings.Count / 2]);
    }

    private static async Task DownloadAsync(StrongBox<long> bytes, CancellationToken stop)
    {
        var buffer = new byte[64 * 1024];
        while (!stop.IsCancellationRequested)
        {
            try
            {
                using var response = await Http.GetAsync(DownUrl + 50_000_000, HttpCompletionOption.ResponseHeadersRead, stop).ConfigureAwait(false);
                response.EnsureSuccessStatusCode();
                await using var stream = await response.Content.ReadAsStreamAsync(stop).ConfigureAwait(false);
                int read;
                while ((read = await stream.ReadAsync(buffer, stop).ConfigureAwait(false)) > 0)
                    Interlocked.Add(ref bytes.Value, read);
            }
            catch (Exception e) when (e is OperationCanceledException or HttpRequestException or IOException)
            {
                if (stop.IsCancellationRequested)
                    return;
                await Task.Delay(200, stop).ConfigureAwait(false);
            }
        }
    }

    private static async Task UploadAsync(StrongBox<long> bytes, CancellationToken stop)
    {
        while (!stop.IsCancellationRequested)
        {
            try
            {
                using var content = new StreamContent(new CountingStream(8_000_000, bytes), 64 * 1024);
                content.Headers.ContentType = new System.Net.Http.Headers.MediaTypeHeaderValue("application/octet-stream");
                using var response = await Http.PostAsync(UpUrl, content, stop).ConfigureAwait(false);
            }
            catch (Exception e) when (e is OperationCanceledException or HttpRequestException or IOException)
            {
                if (stop.IsCancellationRequested)
                    return;
                await Task.Delay(200, stop).ConfigureAwait(false);
            }
        }
    }

    /// <summary>A body of filler that counts what has been read from it, which is what has gone out.</summary>
    private sealed class CountingStream(long length, StrongBox<long> counter) : Stream
    {
        private static readonly byte[] Filler = RandomFiller();
        private long _position;

        private static byte[] RandomFiller()
        {
            var bytes = new byte[64 * 1024];
            Random.Shared.NextBytes(bytes);
            return bytes;
        }

        public override int Read(byte[] buffer, int offset, int count) => Read(buffer.AsSpan(offset, count));

        public override int Read(Span<byte> buffer)
        {
            var n = (int)Math.Min(Math.Min(buffer.Length, Filler.Length), length - _position);
            if (n <= 0)
                return 0;
            Filler.AsSpan(0, n).CopyTo(buffer);
            _position += n;
            Interlocked.Add(ref counter.Value, n);
            return n;
        }

        public override bool CanRead => true;
        public override bool CanSeek => false;
        public override bool CanWrite => false;
        public override long Length => length;
        public override long Position { get => _position; set => throw new NotSupportedException(); }
        public override void Flush() { }
        public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
        public override void SetLength(long value) => throw new NotSupportedException();
        public override void Write(byte[] buffer, int offset, int count) => throw new NotSupportedException();
    }
}
