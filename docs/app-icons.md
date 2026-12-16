# Program logos on the Install page

The Install page shows each program on its list with the program's own logo. The logos are built
into Nostos (`src/Nostos.App/Assets/AppIcons`, one 64-pixel PNG per winget id) rather than fetched,
so the page draws them at once and offline, and nothing is asked of any image host while it runs.

They were collected once, in this order of preference:

1. **The Microsoft Store's logo**, where the program is in the Store: the publisher's own artwork.
2. **UniGetUI's icon database** (`screenshot-database-v2.json` in the UniGetUI repository), which
   maps winget ids to icons, for programs not in the Store.
3. **The project's or vendor's own artwork**, for the few neither had.

Each was trimmed of empty margins, centred on a square and scaled to 64 pixels. The logos are the
trademarks of their owners and are shown only to identify the program being installed.

A program found by searching, rather than on the list, has no logo and shows its initial.

To add a program to the list, add its logo here under its winget id; a test fails until it has one.

| Program | winget id | Source | From |
| --- | --- | --- | --- |
| Firefox | `Mozilla.Firefox` | Microsoft Store | <https://store-images.s-microsoft.com/image/apps.7279.14473293538384797.bcb417dc-ffbe-444e-9589-e6a25f04ad52.156eed19-aa35-4e69-96a7-c11abd7f887d> |
| Google Chrome | `Google.Chrome` | UniGetUI icon database | <https://i.postimg.cc/yd2gGCZY/chrome-icon.png> |
| Brave | `Brave.Brave` | Microsoft Store | <https://images-eds-ssl.xboxlive.com/image?url=4rt9.lXDC4H_93laV1_eHM0OYfiFeMI2p9MWie0CvL99U4GA1gf6_kayTt_kBblFwHwo8BW8JXlqfnYxKPmmBc3Lcvxbd8eZCmz27OOU4CQLaqTs7OGPt7wBrZ7L6A4UAyDNtX5BzvrlgKjDHF8v6aIve2yPn54_XVdCIe4U1j4-&format=png&w=256&h=256> |
| LibreWolf | `LibreWolf.LibreWolf` | Microsoft Store | <https://store-images.s-microsoft.com/image/apps.43839.14390997908833564.5d3b63fe-0161-49a3-9310-00ac06602fcd.7f8758e9-0b21-4425-a9bc-ffa267c92a8f> |
| Vivaldi | `Vivaldi.Vivaldi` | Microsoft Store | <https://images-eds-ssl.xboxlive.com/image?url=4rt9.lXDC4H_93laV1_eHHFT949fUipzkiFOBH3fAiZZUCdYojwUyX2aTonS1aIwMrx6NUIsHfUHSLzjGJFxxg753jzlzDNblmO59ul5I1gXz4SoJwXMKQ.rQDVGelF8PIHy3wf8yw7NdrPMXioxHju5Woqf.tDstmkRYNVtUdo-&format=png&w=256&h=256> |
| Discord | `Discord.Discord` | Microsoft Store | <https://images-eds-ssl.xboxlive.com/image?url=4rt9.lXDC4H_93laV1_eHM0OYfiFeMI2p9MWie0CvL99U4GA1gf6_kayTt_kBblFwHwo8BW8JXlqfnYxKPmmBevsdZpJiIhrXJKvOSYipsYbqdUBBn6r6Hb.keWYwuyu5QJ84NCtr5ij3JMrlPglnBeeDch3kJBTCQneZnfl9dA-&format=png&w=256&h=256> |
| Telegram | `Telegram.TelegramDesktop` | Microsoft Store | <https://store-images.s-microsoft.com/image/apps.28846.14473651905739879.7f43362d-1933-408d-9e83-d87d2265f4cf.a6be247d-0433-4b8a-ad2f-536e801f6b61> |
| Signal | `OpenWhisperSystems.Signal` | Microsoft Store | <https://images-eds-ssl.xboxlive.com/image?url=4rt9.lXDC4H_93laV1_eHHFT949fUipzkiFOBH3fAiZZUCdYojwUyX2aTonS1aIwMrx6NUIsHfUHSLzjGJFxxn756ABW9EbgTVkhBYCTzd2jOHyKq6ej8_HbQB4_8YhwUgH8fc5vUw.DieYsgMfwvKN1rxqFgE34mpRNu3sC6Uo-&format=png&w=256&h=256> |
| Zoom | `Zoom.Zoom` | Microsoft Store | <https://images-eds-ssl.xboxlive.com/image?url=4rt9.lXDC4H_93laV1_eHM0OYfiFeMI2p9MWie0CvL99U4GA1gf6_kayTt_kBblFwHwo8BW8JXlqfnYxKPmmBfLf9EetALaWlLDJdgfp14FAtJl7mHqbui.GtMR8.6yyQL7UbLxCNSp1wsDDsGUUFjMsqHN0Qxr8_ApNmb7EhpI-&format=png&w=256&h=256> |
| Microsoft Teams | `Microsoft.Teams` | Microsoft Store | <https://images-eds-ssl.xboxlive.com/image?url=4rt9.lXDC4H_93laV1_eHHFT949fUipzkiFOBH3fAiZZUCdYojwUyX2aTonS1aIwMrx6NUIsHfUHSLzjGJFxxi87FXbfaqfqVR.HAnzNbchdxTrX6oTHYnKJYGjY.uNRLC1xtHwTCnBNHfwM.TY69WKyCTG.bjYnwWsp6KkJsEM-&format=png&w=256&h=256> |
| Slack | `SlackTechnologies.Slack` | Microsoft Store | <https://store-images.s-microsoft.com/image/apps.42903.9007199266520068.549693d0-8fb2-40a9-8093-3f6709ddc1cc.e3d16d17-f700-4f2d-984e-2b19d76ad3ad> |
| Thunderbird | `Mozilla.Thunderbird` | Microsoft Store | <https://store-images.s-microsoft.com/image/apps.59713.13895053440691815.be0060a9-4ff9-4c56-968e-9c5e4355d114.5483d7b4-d36e-42a2-be44-d27f137a438a> |
| Steam | `Valve.Steam` | Project or vendor artwork | <https://upload.wikimedia.org/wikipedia/commons/thumb/8/83/Steam_icon_logo.svg/250px-Steam_icon_logo.svg.png> |
| Epic Games Launcher | `EpicGames.EpicGamesLauncher` | Microsoft Store | <https://images-eds-ssl.xboxlive.com/image?url=4rt9.lXDC4H_93laV1_eHM0OYfiFeMI2p9MWie0CvL99U4GA1gf6_kayTt_kBblFwHwo8BW8JXlqfnYxKPmmBaCZi8ClpwbXOgA6G7dvea8Gbvg7Jl5q5KkOXXrhITziQL4GV8rUezf5Cdg8HQYZO1VAfBbposITtEOw8Ve5BF0-&format=png&w=256&h=256> |
| GOG Galaxy | `GOG.Galaxy` | Project or vendor artwork | <https://www.gog.com/apple-touch-icon.png> |
| Ubisoft Connect | `Ubisoft.Connect` | UniGetUI icon database | <https://play-lh.googleusercontent.com/f868E2XQBpfl677hykMnZ4_HlKqrOs0fUhuwy0TC9ZI_PQLn99RtBV2kQ7Z50OtQkw> |
| EA app | `ElectronicArts.EADesktop` | Project or vendor artwork | <https://upload.wikimedia.org/wikipedia/commons/thumb/0/0d/Electronic-Arts-Logo.svg/250px-Electronic-Arts-Logo.svg.png> |
| Battle.net | `Blizzard.BattleNet` | Microsoft Store | <https://images-eds-ssl.xboxlive.com/image?url=4rt9.lXDC4H_93laV1_eHHFT949fUipzkiFOBH3fAiZZUCdYojwUyX2aTonS1aIwMrx6NUIsHfUHSLzjGJFxxjy17NeLjRXKXR31hJZPSREFWR1kUHt.Q1tynkPrCx7uU0.Lmn.3Ys.42FTi.ZjKaLtCoO33r.pzqKbtAusPNvA-&format=png&w=256&h=256> |
| MSI Afterburner | `Guru3D.Afterburner` | Project or vendor artwork | <https://community.chocolatey.org/content/packageimages/msiafterburner.4.6.5.png> |
| VLC | `VideoLAN.VLC` | Project or vendor artwork | <https://i.imgur.com/k4W1Nm1.png> |
| Spotify | `Spotify.Spotify` | Project or vendor artwork | <https://cdn-icons-png.flaticon.com/512/174/174872.png> |
| OBS Studio | `OBSProject.OBSStudio` | Microsoft Store | <https://images-eds-ssl.xboxlive.com/image?url=4rt9.lXDC4H_93laV1_eHHFT949fUipzkiFOBH3fAiZZUCdYojwUyX2aTonS1aIwMrx6NUIsHfUHSLzjGJFxxrAWesIFQqd_JTUGW7KWQr7AR7Cn9Ot_rAi9b3kuQ61iMGsalz3VOwI1kYsPLoYMJfDsSWkJhj5eu9msG9losv0-&format=png&w=256&h=256> |
| HandBrake | `HandBrake.HandBrake` | UniGetUI icon database | <https://upload.wikimedia.org/wikipedia/commons/d/d9/HandBrake_Icon.png> |
| Audacity | `Audacity.Audacity` | Project or vendor artwork | <https://forum.audacityteam.org/uploads/default/original/1X/81a69b20bcd548215067cfaceccc8a10bfa2d176.png> |
| ImageGlass | `DuongDieuPhap.ImageGlass` | UniGetUI icon database | <https://i.postimg.cc/ncpmLSDW/imageglass.png> |
| ShareX | `ShareX.ShareX` | Microsoft Store | <https://store-images.s-microsoft.com/image/apps.48570.13510798887692934.c184c40e-9bd1-4456-97e3-41e7901f5c73.c21a627b-b6d2-49a1-815a-86ced6e3b9fe> |
| 7-Zip | `7zip.7zip` | UniGetUI icon database | <https://i.postimg.cc/CLMvJ2Fp/image.png> |
| Everything | `voidtools.Everything` | UniGetUI icon database | <https://i.postimg.cc/rpwsh2hZ/everything-icon.png> |
| PowerToys | `Microsoft.PowerToys` | Microsoft Store | <https://images-eds-ssl.xboxlive.com/image?url=4rt9.lXDC4H_93laV1_eHM0OYfiFeMI2p9MWie0CvL99U4GA1gf6_kayTt_kBblFwHwo8BW8JXlqfnYxKPmmBRY0umJKt.GQbXbqRe3O0.PrCqIycSiRdeGINYu7JT4eoliZlTCLH9987RHqdqCx_8OUYOnq7dk44xdlrH0wlbc-&format=png&w=256&h=256> |
| Notepad++ | `Notepad++.Notepad++` | UniGetUI icon database | <https://upload.wikimedia.org/wikipedia/commons/f/f5/Notepad_plus_plus.png> |
| WizTree | `AntibodySoftware.WizTree` | UniGetUI icon database | <https://antibodysoftware-17031.kxcdn.com/images/wiztree445x.png> |
| qBittorrent | `qBittorrent.qBittorrent` | UniGetUI icon database | <https://i.ibb.co/9mQ0y0MX/Image.png> |
| Windows Terminal | `Microsoft.WindowsTerminal` | Microsoft Store | <https://store-images.s-microsoft.com/image/apps.8232.13926773940052066.8978812d-6c65-429b-835d-2cecd178e2d7.7cb2976d-0593-49c3-8ab7-8bce4a09d750> |
| LibreOffice | `TheDocumentFoundation.LibreOffice` | UniGetUI icon database | <https://upload.wikimedia.org/wikipedia/commons/thumb/4/48/LibreOffice_7.5_Main_Icon.svg/250px-LibreOffice_7.5_Main_Icon.svg.png> |
| SumatraPDF | `SumatraPDF.SumatraPDF` | UniGetUI icon database | <https://upload.wikimedia.org/wikipedia/commons/7/7b/Sumatra_PDF_logo.png> |
| Obsidian | `Obsidian.Obsidian` | UniGetUI icon database | <https://raw.githubusercontent.com/Fileover/Assets/main/Others/WingetUI/Obsidian/obsidian-icon.png> |
| KeePassXC | `KeePassXCTeam.KeePassXC` | Microsoft Store | <https://images-eds-ssl.xboxlive.com/image?url=4rt9.lXDC4H_93laV1_eHHFT949fUipzkiFOBH3fAiZZUCdYojwUyX2aTonS1aIwMrx6NUIsHfUHSLzjGJFxxioUb3Pvj2X8QEtA5C3bPpsBgK3EXdbdbQwE.Jvr_txC2qkVbO2ASqdNCoSFST4oE1jKIayXGkcFJ1HOSGopSwk-&format=png&w=256&h=256> |
| Bitwarden | `Bitwarden.Bitwarden` | Microsoft Store | <https://store-images.s-microsoft.com/image/apps.24799.14276088864040359.1692422a-6f71-4948-aef3-cad992bea4ad.6d7acc88-57bc-44c0-ab32-be407e0739ca> |
| Malwarebytes | `Malwarebytes.Malwarebytes` | Microsoft Store | <https://images-eds-ssl.xboxlive.com/image?url=4rt9.lXDC4H_93laV1_eHHFT949fUipzkiFOBH3fAiZZUCdYojwUyX2aTonS1aIwMrx6NUIsHfUHSLzjGJFxxpAu1u0JTiZPnmWXMvaF9DSEGDepYaocnRV_eVQSbOuxid_REjE5c4_OUh1WS42LOevMmFvZanaoaTaLd5.sc2A-&format=png&w=256&h=256> |
| CPU-Z | `CPUID.CPU-Z` | UniGetUI icon database | <https://i.postimg.cc/fWjrdd4c/cpu-z.png> |
| GPU-Z | `TechPowerUp.GPU-Z` | UniGetUI icon database | <https://tpucdn.com/images/news/tpu-v1669381101081.png> |
| CrystalDiskInfo | `CrystalDewWorld.CrystalDiskInfo` | Microsoft Store | <https://images-eds-ssl.xboxlive.com/image?url=4rt9.lXDC4H_93laV1_eHM0OYfiFeMI2p9MWie0CvL99U4GA1gf6_kayTt_kBblFwHwo8BW8JXlqfnYxKPmmBZJg_yWExI8S5mi7RDxNN5VmxeA6SNWp2Y9s8wekb7b.HzXzavKETaiLDvkWgf78PU2AtxlxSGRYs.tOm6YWOk4-&format=png&w=256&h=256> |
| Visual Studio Code | `Microsoft.VisualStudioCode` | Microsoft Store | <https://images-eds-ssl.xboxlive.com/image?url=4rt9.lXDC4H_93laV1_eHHFT949fUipzkiFOBH3fAiZZUCdYojwUyX2aTonS1aIwMrx6NUIsHfUHSLzjGJFxxj7kCzMIlSC20SNjaJf9GmESvWFqgy6FNrwzWSIu2lzePyWSz8zg09RAX43OFexidzEE3_7l3auaKk4w9ktJdqg-&format=png&w=256&h=256> |
| Git | `Git.Git` | UniGetUI icon database | <https://unigeticons.meowcat285.com/git.2.46.2.png> |
| Node.js (LTS) | `OpenJS.NodeJS.LTS` | Project or vendor artwork | <https://raw.githubusercontent.com/nodejs/nodejs.org/main/apps/site/public/static/images/favicons/android-chrome-192x192.png> |
| Python 3.13 | `Python.Python.3.13` | Microsoft Store | <https://store-images.s-microsoft.com/image/apps.26308.14338862930618722.55a70171-0f45-4078-a468-4842228cc29c.0f8ad441-d005-45f7-9676-f8da3dd40464> |
| WinSCP | `WinSCP.WinSCP` | UniGetUI icon database | <https://i.postimg.cc/3xtGsCtK/icon.png> |
| PuTTY | `PuTTY.PuTTY` | Microsoft Store | <https://images-eds-ssl.xboxlive.com/image?url=4rt9.lXDC4H_93laV1_eHHFT949fUipzkiFOBH3fAiZZUCdYojwUyX2aTonS1aIwMrx6NUIsHfUHSLzjGJFxxrDCrF4C8KvxYUkHBppqZeaAHgtS.ICnnhnhe3lX0zv1SxVjkHhP1OzDXPQnBsn3EJQ9pIsOO89zmh3bNP4GJlk-&format=png&w=256&h=256> |
