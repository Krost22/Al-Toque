// Órdenes por stdin (separadas por tabuladores) y sucesos en JSON por stdout. Acepta todo lo que le preguntan, salvo los códigos
// después de "hold": esos esperan a "confirm".
using System.Net;
using System.Reflection;
using System.Text.Json;
using AlToque.Core;
using AlToque.Core.Agent;
using AlToque.Core.Discovery;
using AlToque.Core.Pairing;
using AlToque.Core.Storage;
using AlToque.Core.Transfer;

Console.InputEncoding = Console.OutputEncoding = new System.Text.UTF8Encoding(false);
LocalNetwork.IncludeLoopback = true;
if (Environment.GetEnvironmentVariable("ALTOQUE_REGISTRO") is not null)
    AgentLog.Echo = line => Console.Error.WriteLine("C#: " + line);
var home = args[0];
var inbox = Path.Combine(home, "inbox");
Directory.CreateDirectory(inbox);
var gate = new object();
void Say(string ev, object? data = null)
{
    lock (gate)
    {
        Console.WriteLine(JsonSerializer.Serialize(new { ev, data }));
        Console.Out.Flush();
    }
}

var host = AgentHost.Create(new AgentOptions
{
    Paths = AppPaths.Create(Path.Combine(home, "config"), false),
    EnableIpc = false,
    EnableDiscovery = false,
    AllowPairRequests = true,
});
host.Settings.Update(s =>
{
    s.TcpPort = int.Parse(args[1]);
    if (args.Length > 2)
        s.Alias = args[2];
    s.WelcomeDone = true;
    s.ReceiveFolder = inbox;
    s.Avatar = "rana";
    s.LastVersion = AppInfo.Version;
});
PairingPrompt? held = null;
var hold = false;
host.Pairing.PromptRequested += p =>
{
    if (hold)
        held = p;
    else
        p.Confirm(true);
    Say("prompt", new { code = p.Code, peer = p.PeerName });
};
host.OfferReceived += o =>
{
    Say("offer", new { files = o.FileCount, message = o.Message });
    o.Accept();
};
host.TransferStarted += t => Say("started", new { direction = t.Direction.ToString() });
host.TransferFinished += t => Say("finished", new
{
    direction = t.Direction.ToString(), state = t.State.ToString(), error = t.ErrorCode, detail = t.ErrorDetail, paths = t.CompletedPaths,
});
host.Start();
Say("ready", new
{
    id = host.DeviceId, port = host.Server.Port, created = host.IdentityWasCreated, alias = host.Settings.Current.Alias,
    trusted = host.Trust.All.Select(t => new { t.DeviceId, t.Alias }),
    groups = host.Settings.Current.ContactGroups?.Select(g => new { g.Name, g.Members }),
    history = host.History.Recent().Count,
});

const BindingFlags Hidden = BindingFlags.Instance | BindingFlags.NonPublic;
while (Console.ReadLine() is { } line)
{
    var p = line.Split('\t');
    switch (p[0])
    {
        case "window":
            host.Pairing.OpenWindow();
            Say("window");
            break;
        case "hold":
            hold = true;
            break;
        case "confirm":
            held?.Confirm(true);
            break;
        case "pair":
            _ = Task.Run(async () => Say("paired", (await host.Pairing.PairWithAsync(new IPEndPoint(IPAddress.Loopback, int.Parse(p[1])), p[2], CancellationToken.None)).ToString()));
            break;
        case "send":
            var key = host.Trust.Find(p[2])?.PublicKey;
            host.BeginSend(new PeerTarget
            {
                EndPoint = new IPEndPoint(IPAddress.Loopback, int.Parse(p[1])),
                DisplayName = "rust",
                ExpectedDeviceId = p[2],
                PinnedKey = key is null ? null : Convert.FromBase64String(key),
            }, p[3].Split('|'), "hola desde C#");
            break;
        case "chat":
            host.SendChat(p[1], p[2]);
            break;
        case "hint":
            host.Peers.OnHint(new DiscoveryHint(p[2], new IPEndPoint(IPAddress.Loopback, int.Parse(p[1])), "Rust", "windows", false, false, ["burst", "metadata", "message", "chat", "resume"]));
            host.Links.Kick(p[2]);
            break;
        case "group":
            host.Settings.Update(s => s.ContactGroups = ContactGroups.Create(s.ContactGroups, p[1], [p[2]]).Groups);
            break;
        case "chats":
            Say("chats", host.Chats.Messages(p[1]).Select(m => new { m.Text, m.Kind, m.Delivered, m.Seq, m.Result }));
            break;
        case "drop":
            host.Server.GetType().GetMethod("DropConnectionsForTesting", Hidden)!.Invoke(host.Server, null);
            break;
        case "slow":
            host.Client.GetType().GetProperty("ChunkDelayForTesting", Hidden)!.SetValue(host.Client, TimeSpan.FromMilliseconds(int.Parse(p[1])));
            host.Client.GetType().GetProperty("ReconnectDelays", Hidden)!.SetValue(host.Client, Enumerable.Repeat(TimeSpan.FromMilliseconds(150), 12).ToArray());
            break;
        case "quit":
            await host.DisposeAsync();
            Say("bye");
            return;
    }
}
