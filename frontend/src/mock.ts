// A believable machine for the page to run against in a plain browser: the
// development machine itself (CachyOS, pacman, no Flatpak, no snapd),
// thirty applications with editions across sources, updates, a plan runner
// that talks the way the real one does. Icons and screenshots are the real
// Flathub URLs so screenshots of the page show real pictures. Flatpak and Snap
// are searchable through their public stores and carry a setup, so a search
// lists their editions and an install sets the tool up first.
//
// Nothing here is reachable inside the window: api.ts only imports this module
// when `__TAURI_INTERNALS__` is absent.

import { FLATHUB, type FlathubEntry } from "./mock-flathub";
import type {
  App,
  DriversReport,
  FeaturesReport,
  Findings,
  HoldingListing,
  LeftoverItem,
  Edition,
  Event,
  Op,
  Package,
  PackageKind,
  PackageRef,
  Plan,
  PlanPreview,
  PlanStatus,
  Query,
  Screenshot,
  SearchResult,
  SelfUpdate,
  SelfUpdateScreen,
  Settings,
  Shown,
  SourceKind,
  SourceStatus,
  StartupDetail,
  StartupEntry,
  StartupFact,
  StartupReport,
  Step,
  SystemInfo,
  Update,
  UpdateList,
} from "./types";
import { SOURCE_KINDS, sourceLabel } from "./types";

const NOW = Math.floor(Date.now() / 1000);
const DAY = 86400;
const MB = 1000 * 1000;

// ── Browser switches ────────────────────────────────────────────────────────
//
// Only a browser has a query string, and only a browser loads this module.
//   ?fast               every delay is zero (screenshots, tools/shots.mjs)
//   ?hold               the plan runner pauses part way through its first step
//   ?hold=auth          pauses while waiting for the password
//   ?hold=unknown       pauses inside a step that reports no fraction (an AUR build)
//   ?selfupdate=setup   a newer Brokey, for a copy the Windows package installed:
//                       the update dialog comes up and the whole update can be
//                       pressed through (add ?platform=windows)
//   ?selfupdate=asset   the same with an install_asset remedy
//   ?selfupdate=aur     the same with the AUR's own package
//                       Without it this copy is the newest, so no dialog.
//   ?screen=...         with ?selfupdate=setup, the dialog stands still on one
//                       screen: contacting, downloading, unknown, stopping,
//                       done, cancelled, stopped or failed
//   ?told=0             the notice before the first check has not been answered
//   ?leftovers=1        a removal ends with a scan (Discord's, as in the
//                       design's section 6) and the holding area has two
//                       entries, one of them waiting. Combine it with
//                       ?platform=windows
//   ?clearfail=1        with ?leftovers=1, the first move to the holding area
//                       fails (the list is still there to try again from)
//   ?waiting=1          with ?leftovers=1, a removal waits for the uninstaller
//                       until "It has finished" is pressed
//   ?system             the Startup page starts with the system's own shown
// A plan whose operations name a package called "fail-please" fails at that
// step; one naming "no-such-package" cannot be planned at all, so the confirm
// dialog shows what api.plan failing looks like.

const PARAMS = new URLSearchParams(window.location.search);
const FAST = PARAMS.has("fast");
const HOLD: string | null = PARAMS.get("hold");
const LEFTOVERS = PARAMS.get("leftovers") === "1";
const WAITING = PARAMS.get("waiting") === "1";
let clearFailsLeft = PARAMS.get("clearfail") === "1" ? 1 : 0;
const FAIL_ID = "fail-please";
const UNPLANNABLE_ID = "no-such-package";

function delay(ms: number): Promise<void> {
  return new Promise((resolve) => window.setTimeout(resolve, FAST ? 0 : ms));
}

/** Never resolves: the page is left at this point for a picture. */
function hold(): Promise<void> {
  return new Promise(() => undefined);
}

// ── The machine ─────────────────────────────────────────────────────────────

const WINDOWS = PARAMS.get("platform") === "windows";

// ?platform=windows draws the Windows shell (the Features page in the Drivers
// slot, Administrator wording) and a Windows machine: its sources, and the
// same applications installed from Add/Remove Programs, winget, Chocolatey,
// Scoop and the Store (see windowsApps below).
const SYSTEM: SystemInfo = WINDOWS
  ? { distro_id: "windows", distro_like: [], pretty_name: "Windows 11 Pro", arch: "x86_64", desktop: null, session: null, platform: "windows" }
  : { distro_id: "cachyos", distro_like: ["arch"], pretty_name: "CachyOS", arch: "x86_64", desktop: "COSMIC", session: "wayland", platform: "linux" };

const WINDOWS_SOURCES: SourceStatus[] = [
  { kind: "arp", available: true, reason: null, detail: "Add/Remove Programs", searchable: false, setup: null },
  { kind: "winget", available: true, reason: null, detail: "winget 1.12", searchable: true, setup: null },
  { kind: "choco", available: true, reason: null, detail: "Chocolatey 2.5", searchable: true, setup: null },
  { kind: "scoop", available: true, reason: null, detail: "main, extras", searchable: true, setup: null },
  { kind: "msix", available: true, reason: null, detail: "Microsoft Store", searchable: true, setup: null },
  { kind: "github", available: true, reason: null, detail: "releases", searchable: true, setup: null },
  { kind: "features", available: true, reason: null, detail: "Windows features", searchable: false, setup: null },
];

const LINUX_SOURCES: SourceStatus[] = [
  { kind: "pacman", available: true, reason: null, detail: "core, extra, multilib, cachyos", searchable: true, setup: null },
  { kind: "aur", available: true, reason: null, detail: "makepkg", searchable: true, setup: null },
  {
    kind: "flatpak",
    available: false,
    reason: "Flatpak is not installed. Its applications are listed in search, and installing one sets Flatpak up first.",
    detail: null,
    searchable: true,
    setup: {
      label: "Install Flatpak",
      sentence: "Installs Flatpak and adds Flathub, then Flatpak applications can be installed and updated here.",
    },
  },
  {
    kind: "snap",
    available: false,
    reason: "snapd is not installed. Snap applications are listed in search, and installing one sets snapd up first.",
    detail: null,
    searchable: true,
    setup: {
      label: "Install snapd",
      sentence: "Installs snapd and starts its service, then Snap applications can be installed and updated here. snapd comes from the AUR.",
    },
  },
  {
    kind: "apt",
    available: false,
    reason: "apt is for Debian-based systems; this is CachyOS.",
    detail: null,
    searchable: false,
    setup: null,
  },
  {
    kind: "dnf",
    available: false,
    reason: "dnf is for Fedora-based systems; this is CachyOS.",
    detail: null,
    searchable: false,
    setup: null,
  },
  { kind: "github", available: true, reason: null, detail: "releases", searchable: true, setup: null },
  { kind: "fwupd", available: true, reason: null, detail: "fwupdmgr 2.1.7", searchable: false, setup: null },
  { kind: "chwd", available: true, reason: null, detail: "chwd", searchable: false, setup: null },
];

const SOURCES: SourceStatus[] = WINDOWS ? WINDOWS_SOURCES : LINUX_SOURCES;

/** Formats set up while this mock "session" runs; ?notice=flatpak starts with one. */
const setUpThisSession = new Set<SourceKind>(
  (PARAMS.get("notice") ?? "")
    .split(",")
    .filter((k): k is SourceKind => k === "flatpak" || k === "snap"),
);

function available(kind: SourceKind): boolean {
  return SOURCES.some((s) => s.kind === kind && s.available);
}

/** Answers a search: the tool is here, or the source's public store answers without it. */
function searchable(kind: SourceKind): boolean {
  return SOURCES.some((s) => s.kind === kind && (s.available || s.searchable));
}

/** What a finished setup makes of the source: the tool is here and the setup is spent. */
function markAvailable(kind: SourceKind) {
  const status = SOURCES.find((s) => s.kind === kind);
  if (!status) return;
  // Set up during this session, so a real desktop would not list its applications until the next login.
  if (kind === "flatpak" || kind === "snap") setUpThisSession.add(kind);
  status.available = true;
  status.reason = null;
  status.detail = kind === "flatpak" ? "flathub" : kind === "snap" ? "snapd 2.72" : status.detail;
  status.setup = null;
}

// ── The applications ────────────────────────────────────────────────────────

interface PacmanSpec {
  id: string;
  repo: "extra" | "multilib" | "cachyos";
  version: string;
  installed?: boolean;
  update?: string;
  download: number;
  size: number;
}

interface AurSpec {
  id: string;
  version: string;
  installed?: boolean;
  update?: string;
  votes: number;
  outOfDate?: boolean;
  matchedByName?: boolean;
}

interface FlatpakSpec {
  installed?: boolean;
  update?: string;
  download: number;
  size: number;
  installs: number;
}

interface SnapSpec {
  id: string;
  version: string;
}

interface GithubSpec {
  repo: string;
  version: string;
  installed?: boolean;
  update?: string;
  asset: string;
  size: number;
}

interface AppSpec {
  key: string;
  flathub?: FlathubEntry;
  pacman?: PacmanSpec;
  aur?: AurSpec;
  flatpak?: FlatpakSpec;
  snap?: SnapSpec;
  github?: GithubSpec;
  popularity: number;
  daysAgo: number;
}

const MULLVAD: FlathubEntry = {
  name: "Mullvad VPN",
  summary: "Privacy is a universal right",
  description:
    "<p>The Mullvad VPN client. Connect to WireGuard servers in 40 countries, with DNS content blockers, split tunnelling and a kill switch.</p><ul><li>No account details: a numbered account and nothing else.</li><li>Multihop and DAITA against traffic analysis.</li></ul>",
  icon: "",
  developer: "Mullvad VPN AB",
  categories: ["Network", "Security"],
  licence: "GPL-3.0-only",
  homepage: "https://mullvad.net",
  version: "2026.6",
  updated: NOW - 9 * DAY,
  screenshots: [],
};

const fh = (id: string): FlathubEntry => FLATHUB[id];

const SPECS: AppSpec[] = [
  {
    key: "com.valvesoftware.Steam",
    flathub: fh("com.valvesoftware.Steam"),
    pacman: { id: "steam", repo: "multilib", version: "1.0.0.85-1", installed: true, download: 3.4 * MB, size: 5.8 * MB },
    aur: { id: "steam-native-runtime", version: "1.0.0.85-1", votes: 412, matchedByName: true },
    flatpak: { download: 12.1 * MB, size: 41 * MB, installs: 214_530 },
    snap: { id: "steam", version: "1.0.0.85" },
    popularity: 0.98,
    daysAgo: 12,
  },
  {
    key: "org.gimp.GIMP",
    flathub: fh("org.gimp.GIMP"),
    pacman: { id: "gimp", repo: "extra", version: "3.2.6-1", download: 34 * MB, size: 152 * MB },
    aur: { id: "gimp-devel", version: "3.3.1-1", votes: 88, matchedByName: true },
    flatpak: { installed: true, download: 121 * MB, size: 412 * MB, installs: 98_410 },
    snap: { id: "gimp", version: "3.2.6" },
    popularity: 0.9,
    daysAgo: 4,
  },
  {
    key: "org.mozilla.firefox",
    flathub: fh("org.mozilla.firefox"),
    pacman: { id: "firefox", repo: "extra", version: "155.0-1", installed: true, update: "155.0.1-1", download: 71 * MB, size: 262 * MB },
    aur: { id: "firefox-nightly-bin", version: "157.0a1-1", votes: 150, matchedByName: true },
    flatpak: { download: 96 * MB, size: 301 * MB, installs: 310_200 },
    snap: { id: "firefox", version: "155.0.1" },
    popularity: 0.97,
    daysAgo: 1,
  },
  {
    key: "org.videolan.VLC",
    flathub: fh("org.videolan.VLC"),
    pacman: { id: "vlc", repo: "extra", version: "3.0.23-2", download: 21 * MB, size: 79 * MB },
    flatpak: { download: 44 * MB, size: 132 * MB, installs: 188_900 },
    snap: { id: "vlc", version: "3.0.23" },
    popularity: 0.88,
    daysAgo: 30,
  },
  {
    key: "org.blender.Blender",
    flathub: fh("org.blender.Blender"),
    pacman: { id: "blender", repo: "extra", version: "17:5.2-1", download: 132 * MB, size: 480 * MB },
    aur: { id: "blender-bin", version: "5.2-1", votes: 210, matchedByName: true },
    flatpak: { download: 310 * MB, size: 980 * MB, installs: 76_300 },
    snap: { id: "blender", version: "5.2" },
    popularity: 0.86,
    daysAgo: 6,
  },
  {
    key: "org.inkscape.Inkscape",
    flathub: fh("org.inkscape.Inkscape"),
    pacman: { id: "inkscape", repo: "extra", version: "1.4.4-1", installed: true, download: 28 * MB, size: 190 * MB },
    flatpak: { download: 88 * MB, size: 290 * MB, installs: 62_700 },
    snap: { id: "inkscape", version: "1.4.4" },
    popularity: 0.8,
    daysAgo: 40,
  },
  {
    key: "com.discordapp.Discord",
    flathub: fh("com.discordapp.Discord"),
    pacman: { id: "discord", repo: "extra", version: "1.0.157-1", download: 78 * MB, size: 235 * MB },
    aur: { id: "discord-canary", version: "0.0.812-1", votes: 190, matchedByName: true },
    flatpak: { installed: true, update: "1.0.158", download: 82 * MB, size: 251 * MB, installs: 255_100 },
    snap: { id: "discord", version: "1.0.157" },
    popularity: 0.93,
    daysAgo: 2,
  },
  {
    key: "com.spotify.Client",
    flathub: fh("com.spotify.Client"),
    aur: { id: "spotify", version: "1.2.95.453-1", votes: 1257 },
    flatpak: { download: 110 * MB, size: 330 * MB, installs: 402_800 },
    snap: { id: "spotify", version: "1.2.95.453" },
    popularity: 0.92,
    daysAgo: 8,
  },
  {
    key: "com.obsproject.Studio",
    flathub: fh("com.obsproject.Studio"),
    pacman: { id: "obs-studio", repo: "extra", version: "32.2.2-1", installed: true, download: 14 * MB, size: 58 * MB },
    aur: { id: "obs-studio-git", version: "32.2.2.r14-1", votes: 61, matchedByName: true },
    flatpak: { download: 160 * MB, size: 520 * MB, installs: 143_000 },
    snap: { id: "obs-studio", version: "32.2.2" },
    popularity: 0.85,
    daysAgo: 5,
  },
  {
    key: "org.kde.kdenlive",
    flathub: fh("org.kde.kdenlive"),
    pacman: { id: "kdenlive", repo: "extra", version: "26.08.1-1", download: 21 * MB, size: 88 * MB },
    flatpak: { download: 240 * MB, size: 760 * MB, installs: 51_200 },
    snap: { id: "kdenlive", version: "26.08.1" },
    popularity: 0.7,
    daysAgo: 3,
  },
  {
    key: "org.libreoffice.LibreOffice",
    flathub: fh("org.libreoffice.LibreOffice"),
    pacman: { id: "libreoffice-fresh", repo: "extra", version: "26.8.0-1", installed: true, update: "26.8.0.3-1", download: 190 * MB, size: 690 * MB },
    aur: { id: "libreoffice-still", version: "26.2.6-1", votes: 34, matchedByName: true },
    flatpak: { download: 340 * MB, size: 1020 * MB, installs: 271_400 },
    snap: { id: "libreoffice", version: "26.8.0.3" },
    popularity: 0.9,
    daysAgo: 1,
  },
  {
    key: "org.kde.krita",
    flathub: fh("org.kde.krita"),
    pacman: { id: "krita", repo: "extra", version: "5.3.3-1", download: 96 * MB, size: 310 * MB },
    aur: { id: "krita-plus-bin", version: "5.3.3-1", votes: 27, matchedByName: true },
    flatpak: { download: 150 * MB, size: 480 * MB, installs: 84_600 },
    snap: { id: "krita", version: "5.3.3" },
    popularity: 0.78,
    daysAgo: 14,
  },
  {
    key: "org.mozilla.Thunderbird",
    flathub: fh("org.mozilla.Thunderbird"),
    pacman: { id: "thunderbird", repo: "extra", version: "140.10.1-1", installed: true, update: "140.10.2-1", download: 66 * MB, size: 240 * MB },
    flatpak: { download: 92 * MB, size: 280 * MB, installs: 96_100 },
    snap: { id: "thunderbird", version: "140.10.2esr" },
    popularity: 0.82,
    daysAgo: 2,
  },
  {
    key: "org.telegram.desktop",
    flathub: fh("org.telegram.desktop"),
    pacman: { id: "telegram-desktop", repo: "extra", version: "7.1.5-1", download: 38 * MB, size: 140 * MB },
    aur: { id: "telegram-desktop-bin", version: "7.1.5-1", votes: 230, matchedByName: true },
    flatpak: { installed: true, download: 52 * MB, size: 170 * MB, installs: 168_300 },
    snap: { id: "telegram-desktop", version: "7.1.5" },
    popularity: 0.87,
    daysAgo: 3,
  },
  {
    key: "org.signal.Signal",
    flathub: fh("org.signal.Signal"),
    pacman: { id: "signal-desktop", repo: "extra", version: "8.27.0-1", download: 98 * MB, size: 310 * MB },
    aur: { id: "signal-desktop-beta", version: "8.28.0.beta.1-1", votes: 44, matchedByName: true },
    flatpak: { download: 120 * MB, size: 360 * MB, installs: 141_700 },
    snap: { id: "signal-desktop", version: "8.27.0" },
    popularity: 0.84,
    daysAgo: 4,
  },
  {
    key: "com.bitwarden.desktop",
    flathub: fh("com.bitwarden.desktop"),
    pacman: { id: "bitwarden", repo: "extra", version: "2026.7.2-1", installed: true, update: "2026.8.0-1", download: 88 * MB, size: 270 * MB },
    flatpak: { download: 104 * MB, size: 320 * MB, installs: 73_900 },
    snap: { id: "bitwarden", version: "2026.8.0" },
    popularity: 0.79,
    daysAgo: 6,
  },
  {
    key: "com.usebottles.bottles",
    flathub: fh("com.usebottles.bottles"),
    aur: { id: "bottles", version: "67.3-1", votes: 156 },
    flatpak: { installed: true, download: 46 * MB, size: 160 * MB, installs: 132_600 },
    popularity: 0.81,
    daysAgo: 20,
  },
  {
    key: "net.lutris.Lutris",
    flathub: fh("net.lutris.Lutris"),
    pacman: { id: "lutris", repo: "extra", version: "0.5.22-1", installed: true, download: 4.2 * MB, size: 15 * MB },
    aur: { id: "lutris-git", version: "0.5.22.r30-1", votes: 72, matchedByName: true },
    flatpak: { download: 120 * MB, size: 400 * MB, installs: 158_200 },
    popularity: 0.83,
    daysAgo: 33,
  },
  {
    key: "com.heroicgameslauncher.hgl",
    flathub: fh("com.heroicgameslauncher.hgl"),
    aur: { id: "heroic-games-launcher-bin", version: "2.22.1-1", votes: 168 },
    flatpak: { download: 130 * MB, size: 410 * MB, installs: 121_900 },
    popularity: 0.8,
    daysAgo: 11,
  },
  {
    key: "net.davidotek.pupgui2",
    flathub: fh("net.davidotek.pupgui2"),
    aur: { id: "protonup-qt", version: "2.15.1-1", votes: 90 },
    flatpak: { installed: true, update: "2.16.0", download: 60 * MB, size: 190 * MB, installs: 95_400 },
    popularity: 0.72,
    daysAgo: 7,
  },
  {
    key: "dev.zed.Zed",
    flathub: fh("dev.zed.Zed"),
    pacman: { id: "zed", repo: "extra", version: "1.19.1-1", installed: true, update: "1.19.2-1", download: 76 * MB, size: 240 * MB },
    aur: { id: "zed-git", version: "1.19.2.r120-1", votes: 39, matchedByName: true },
    flatpak: { download: 98 * MB, size: 310 * MB, installs: 44_700 },
    popularity: 0.74,
    daysAgo: 1,
  },
  {
    key: "com.visualstudio.code",
    flathub: fh("com.visualstudio.code"),
    pacman: { id: "code", repo: "extra", version: "1.137.0-1", download: 92 * MB, size: 350 * MB },
    aur: { id: "visual-studio-code-bin", version: "1.136.1-1", installed: true, update: "1.137.0-1", votes: 1802 },
    flatpak: { download: 130 * MB, size: 420 * MB, installs: 380_500 },
    snap: { id: "code", version: "1.137.0" },
    popularity: 0.95,
    daysAgo: 1,
  },
  {
    key: "md.obsidian.Obsidian",
    flathub: fh("md.obsidian.Obsidian"),
    pacman: { id: "obsidian", repo: "extra", version: "1.13.7-1", installed: true, download: 84 * MB, size: 280 * MB },
    aur: { id: "obsidian-bin", version: "1.13.7-1", votes: 120, matchedByName: true },
    flatpak: { download: 100 * MB, size: 330 * MB, installs: 176_800 },
    snap: { id: "obsidian", version: "1.13.7" },
    popularity: 0.86,
    daysAgo: 9,
  },
  {
    key: "io.mpv.Mpv",
    flathub: fh("io.mpv.Mpv"),
    pacman: { id: "mpv", repo: "extra", version: "1:0.40.0-3", installed: true, update: "1:0.41.0-1", download: 1.9 * MB, size: 4.6 * MB },
    aur: { id: "mpv-git", version: "0.41.0.r45-1", votes: 250, matchedByName: true },
    flatpak: { download: 34 * MB, size: 110 * MB, installs: 87_300 },
    snap: { id: "mpv", version: "0.41.0" },
    popularity: 0.77,
    daysAgo: 2,
  },
  {
    key: "org.audacityteam.Audacity",
    flathub: fh("org.audacityteam.Audacity"),
    pacman: { id: "audacity", repo: "extra", version: "1:3.7.8-1", download: 12 * MB, size: 48 * MB },
    flatpak: { download: 58 * MB, size: 180 * MB, installs: 102_200 },
    snap: { id: "audacity", version: "3.7.8" },
    popularity: 0.75,
    daysAgo: 18,
  },
  {
    key: "org.godotengine.Godot",
    flathub: fh("org.godotengine.Godot"),
    pacman: { id: "godot", repo: "extra", version: "4.7.2-1", download: 48 * MB, size: 150 * MB },
    aur: { id: "godot-mono-bin", version: "4.7.2-1", votes: 41, matchedByName: true },
    flatpak: { download: 70 * MB, size: 220 * MB, installs: 66_500 },
    snap: { id: "godot", version: "4.7.2" },
    popularity: 0.73,
    daysAgo: 10,
  },
  {
    key: "org.prismlauncher.PrismLauncher",
    flathub: fh("org.prismlauncher.PrismLauncher"),
    pacman: { id: "prismlauncher", repo: "extra", version: "11.1.0-1", download: 6.5 * MB, size: 22 * MB },
    aur: { id: "prismlauncher-git", version: "11.1.0.r12-1", votes: 55, matchedByName: true },
    flatpak: { download: 40 * MB, size: 130 * MB, installs: 58_900 },
    popularity: 0.68,
    daysAgo: 15,
  },
  {
    key: "net.mullvad.MullvadVPN",
    flathub: MULLVAD,
    aur: { id: "mullvad-vpn-bin", version: "2026.5-1", installed: true, update: "2026.6-1", votes: 95 },
    github: { repo: "mullvad/mullvadvpn-app", version: "2026.6", asset: "MullvadVPN-2026.6_x86_64.rpm", size: 96 * MB },
    popularity: 0.66,
    daysAgo: 9,
  },
  {
    key: "im.riot.Riot",
    flathub: fh("im.riot.Riot"),
    pacman: { id: "element-desktop", repo: "extra", version: "1.12.27-1", download: 110 * MB, size: 340 * MB },
    flatpak: { download: 130 * MB, size: 400 * MB, installs: 49_800 },
    snap: { id: "element-desktop", version: "1.12.27" },
    popularity: 0.64,
    daysAgo: 5,
  },
  {
    key: "com.github.johnfactotum.Foliate",
    flathub: fh("com.github.johnfactotum.Foliate"),
    pacman: { id: "foliate", repo: "extra", version: "3.3.0-1", download: 1.1 * MB, size: 4.2 * MB },
    flatpak: { installed: true, update: "3.3.1", download: 8.5 * MB, size: 28 * MB, installs: 31_400 },
    popularity: 0.6,
    daysAgo: 22,
  },
];

// Plain packages: what a search shows when "Show packages" is on.
interface PlainSpec {
  id: string;
  repo: "core" | "extra" | "cachyos";
  version: string;
  summary: string;
  installed?: boolean;
  update?: string;
  download: number;
  size: number;
}

const PLAIN: PlainSpec[] = [
  { id: "linux-cachyos", repo: "cachyos", version: "7.1.3-2", summary: "The Linux CachyOS scheduler kernel with other patches and improvements", installed: true, update: "7.1.4-1", download: 190 * MB, size: 210 * MB },
  { id: "mesa", repo: "extra", version: "1:25.2.3-1", summary: "Open-source OpenGL drivers", installed: true, update: "1:25.2.4-1", download: 38 * MB, size: 170 * MB },
  { id: "nvidia-open-dkms", repo: "extra", version: "590.44.02-1", summary: "NVIDIA open kernel modules, DKMS", installed: true, download: 60 * MB, size: 210 * MB },
  { id: "pipewire", repo: "extra", version: "1:1.6.2-1", summary: "Low-latency audio/video router and processor", installed: true, download: 1.4 * MB, size: 5.1 * MB },
  { id: "ripgrep", repo: "extra", version: "15.1.0-1", summary: "A search tool that combines the usability of ag with the raw speed of grep", installed: true, download: 1.6 * MB, size: 4.9 * MB },
  { id: "fd", repo: "extra", version: "10.3.0-1", summary: "Simple, fast and user-friendly alternative to find", download: 0.9 * MB, size: 3.1 * MB },
  { id: "python", repo: "core", version: "3.14.1-1", summary: "The Python programming language", installed: true, download: 24 * MB, size: 110 * MB },
];

function picture(url: string | null | undefined): Package["icon"] {
  return url ? { kind: "url", value: url } : null;
}

function screenshots(entry: FlathubEntry): Screenshot[] {
  return entry.screenshots.map((s) => ({
    image: { kind: "url", value: s.image },
    thumbnail: { kind: "url", value: s.thumb },
    caption: s.caption,
    width: s.width || null,
    height: s.height || null,
  }));
}

function basePackage(source: SourceKind, id: string, entry: FlathubEntry, kind: PackageKind = "app"): Package {
  return {
    source,
    id,
    name: entry.name,
    kind,
    summary: entry.summary,
    description: entry.description,
    version: null,
    installed_version: null,
    installed: false,
    repo: null,
    licence: entry.licence,
    homepage: entry.homepage,
    developer: entry.developer,
    updated: entry.updated,
    download_size: null,
    installed_size: null,
    popularity: null,
    popularity_label: null,
    icon: picture(entry.icon),
    screenshots: screenshots(entry),
    categories: entry.categories,
    appstream_id: null,
    out_of_date: false,
    sandboxed: false,
    facts: [],
  };
}

function buildApp(spec: AppSpec): App {
  const entry = spec.flathub ?? MULLVAD;
  const updated = NOW - spec.daysAgo * DAY;
  const editions: Edition[] = [];

  if (spec.pacman) {
    const p = spec.pacman;
    const pkg = basePackage("pacman", p.id, entry);
    pkg.version = p.update ?? p.version;
    pkg.installed = Boolean(p.installed);
    pkg.installed_version = p.installed ? p.version : null;
    pkg.repo = p.repo;
    pkg.updated = updated;
    pkg.download_size = p.download;
    pkg.installed_size = p.size;
    pkg.popularity = spec.popularity;
    pkg.appstream_id = spec.key;
    pkg.facts = [
      ["Repository", p.repo],
      ["Packager", "CachyOS build service"],
      ["Build date", new Date(updated * 1000).toLocaleDateString("en-GB")],
    ];
    editions.push({ package: pkg, matched_by: "appstream", confidence: 1 });
  }
  if (spec.aur) {
    const a = spec.aur;
    const pkg = basePackage("aur", a.id, entry);
    pkg.version = a.update ?? a.version;
    pkg.installed = Boolean(a.installed);
    pkg.installed_version = a.installed ? a.version : null;
    pkg.repo = "aur";
    pkg.updated = updated - 2 * DAY;
    pkg.popularity = Math.min(1, a.votes / 2000);
    pkg.popularity_label = `${a.votes} votes`;
    pkg.out_of_date = Boolean(a.outOfDate);
    pkg.facts = [
      ["Maintainer", "spillebulle"],
      ["Votes", String(a.votes)],
      ["Popularity", (a.votes / 87).toFixed(2)],
      ["First submitted", "14 Mar 2021"],
    ];
    editions.push({
      package: pkg,
      matched_by: a.matchedByName ? "name" : "appstream",
      confidence: a.matchedByName ? 0.82 : 1,
    });
    if (!a.matchedByName) pkg.appstream_id = spec.key;
  }
  if (spec.flatpak) {
    const f = spec.flatpak;
    const pkg = basePackage("flatpak", `flathub/app/${spec.key}/x86_64/stable`, entry);
    // A machine without Flatpak has no Flatpak application on it, whatever the fixture says.
    const on = Boolean(f.installed) && available("flatpak");
    pkg.version = f.update ?? entry.version;
    pkg.installed = on;
    pkg.installed_version = on ? entry.version : null;
    pkg.repo = "flathub";
    pkg.updated = updated;
    pkg.download_size = f.download;
    pkg.installed_size = f.size;
    pkg.popularity = Math.min(1, f.installs / 400_000);
    pkg.popularity_label = `${f.installs.toLocaleString("en-GB").replace(/,/g, " ")} installs last month`;
    pkg.sandboxed = true;
    pkg.appstream_id = spec.key;
    pkg.facts = [
      ["Remote", "flathub"],
      ["Runtime", "org.freedesktop.Platform 25.08"],
      ["Installs last month", f.installs.toLocaleString("en-GB").replace(/,/g, " ")],
    ];
    editions.push({ package: pkg, matched_by: "appstream", confidence: 1 });
  }
  if (spec.snap) {
    const s = spec.snap;
    const pkg = basePackage("snap", s.id, entry);
    pkg.version = s.version;
    pkg.repo = "stable";
    pkg.updated = updated;
    pkg.sandboxed = true;
    pkg.appstream_id = spec.key;
    pkg.facts = [["Channel", "stable"]];
    editions.push({ package: pkg, matched_by: "appstream", confidence: 1 });
  }
  if (spec.github) {
    const g = spec.github;
    const pkg = basePackage("github", g.repo, entry);
    pkg.version = g.update ?? g.version;
    pkg.installed = Boolean(g.installed);
    pkg.installed_version = g.installed ? g.version : null;
    pkg.repo = "releases";
    pkg.updated = updated;
    pkg.download_size = g.size;
    pkg.facts = [
      ["Repository", g.repo],
      ["Release", g.version],
      ["Asset", g.asset],
    ];
    editions.push({ package: pkg, matched_by: "name", confidence: 0.7 });
  }
  if (editions.length === 1) editions[0].matched_by = "alone";

  return {
    key: spec.key,
    name: entry.name,
    kind: "app",
    summary: entry.summary,
    icon: picture(entry.icon),
    developer: entry.developer,
    categories: entry.categories,
    installed: editions.some((e) => e.package.installed),
    updated,
    popularity: spec.popularity,
    relevance: 0,
    editions,
  };
}

function buildPlain(spec: PlainSpec): App {
  const pkg: Package = {
    source: "pacman",
    id: spec.id,
    name: spec.id,
    kind: "package",
    summary: spec.summary,
    description: `<p>${spec.summary}.</p>`,
    version: spec.update ?? spec.version,
    installed_version: spec.installed ? spec.version : null,
    installed: Boolean(spec.installed),
    repo: spec.repo,
    licence: "GPL-2.0-only",
    homepage: null,
    developer: null,
    updated: NOW - 3 * DAY,
    download_size: spec.download,
    installed_size: spec.size,
    popularity: 0.3,
    popularity_label: null,
    icon: null,
    screenshots: [],
    categories: [],
    appstream_id: null,
    out_of_date: false,
    sandboxed: false,
    facts: [["Repository", spec.repo]],
  };
  return {
    key: `name:${spec.id}`,
    name: spec.id,
    kind: "package",
    summary: spec.summary,
    icon: null,
    developer: null,
    categories: [],
    installed: pkg.installed,
    updated: pkg.updated,
    popularity: 0.3,
    relevance: 0,
    editions: [{ package: pkg, matched_by: "alone", confidence: 1 }],
  };
}

const SELF_PACKAGE: Package = {
  source: "aur",
  id: "brokey-bin",
  name: "Brokey",
  kind: "app",
  summary: "One store for every place a machine gets software",
  description:
    "<p>Search the distribution's repositories, the AUR, Flatpak, Snap and GitHub releases in one place, install through one flow, and keep drivers and firmware up to date.</p>",
  version: "0.2.0-1",
  installed_version: "0.1.0-1",
  installed: true,
  repo: "aur",
  licence: "GPL-3.0-or-later",
  homepage: "https://github.com/spillebulle/brokey",
  developer: "spillebulle",
  updated: NOW - 1 * DAY,
  download_size: 9.2 * MB,
  installed_size: 24 * MB,
  popularity: 0.1,
  popularity_label: "12 votes",
  icon: null,
  screenshots: [],
  categories: ["System", "PackageManager"],
  appstream_id: "io.github.spillebulle.brokey",
  out_of_date: false,
  sandboxed: false,
  facts: [
    ["Maintainer", "spillebulle"],
    ["Votes", "12"],
  ],
};

// ── The same applications on Windows ────────────────────────────────────────

interface WindowsSpec {
  source: SourceKind;
  id: string;
  version: string;
  update?: string;
  installed?: boolean;
}

/** Where each application comes from on the Windows machine; the rest are a winget edition that is not installed. */
const WINDOWS_EDITIONS: Record<string, WindowsSpec> = {
  "com.valvesoftware.Steam": { source: "arp", id: "Steam", version: "2.10.91.91", installed: true },
  "com.obsproject.Studio": { source: "winget", id: "OBSProject.OBSStudio", version: "32.0.2", installed: true },
  "com.bitwarden.desktop": { source: "winget", id: "Bitwarden.Bitwarden", version: "2026.7.2", update: "2026.8.0", installed: true },
  "md.obsidian.Obsidian": { source: "msix", id: "Dynalist.Obsidian_1.13.7.0_x64__8wekyb3d8bbwe", version: "1.13.7.0", installed: true },
  "dev.zed.Zed": { source: "scoop", id: "zed", version: "1.19.1", update: "1.19.2", installed: true },
  "net.mullvad.MullvadVPN": { source: "choco", id: "mullvad-app", version: "2026.5", update: "2026.6", installed: true },
  "org.mozilla.firefox": { source: "winget", id: "Mozilla.Firefox", version: "155.0", update: "155.0.1", installed: true },
  "com.visualstudio.code": { source: "winget", id: "Microsoft.VisualStudioCode", version: "1.136.1", update: "1.137.0", installed: true },
  "com.discordapp.Discord": { source: "winget", id: "Discord.Discord", version: "1.0.9200", installed: true },
};

/** An application as the Windows machine has it: its Windows edition, and its GitHub one where there is one. */
function windowsApp(app: App): App | null {
  if (app.kind !== "app") return null;
  const spec = WINDOWS_EDITIONS[app.key] ?? { source: "winget", id: app.key, version: "1.0" };
  const base = app.editions[0].package;
  const pkg: Package = {
    ...base,
    source: spec.source,
    id: spec.id,
    version: spec.update ?? spec.version,
    installed: Boolean(spec.installed),
    installed_version: spec.installed ? spec.version : null,
    repo: null,
    download_size: null,
    sandboxed: false,
    facts: [],
  };
  const github = app.editions.filter((e) => e.package.source === "github");
  const editions: Edition[] = [{ package: pkg, matched_by: github.length > 0 ? "name" : "alone", confidence: 1 }, ...github];
  return { ...app, editions, installed: pkg.installed };
}

function windowsApps(apps: App[]): App[] {
  return apps.flatMap((a) => {
    if (a.key === "io.github.spillebulle.brokey") {
      const pkg: Package = { ...SELF_PACKAGE, source: "arp", id: "Brokey", version: "0.2.0", installed_version: "0.1.0", repo: null };
      return [{ ...a, editions: [{ package: pkg, matched_by: "alone" as const, confidence: 1 }] }];
    }
    const w = windowsApp(a);
    return w ? [w] : [];
  });
}

const LINUX_APPS: App[] = [
  ...SPECS.map(buildApp),
  {
    key: "io.github.spillebulle.brokey",
    name: "Brokey",
    kind: "app",
    summary: SELF_PACKAGE.summary,
    icon: null,
    developer: "spillebulle",
    categories: SELF_PACKAGE.categories,
    installed: true,
    updated: SELF_PACKAGE.updated,
    popularity: 0.1,
    relevance: 0,
    editions: [{ package: SELF_PACKAGE, matched_by: "alone", confidence: 1 }],
  },
  ...PLAIN.map(buildPlain),
];

const APPS: App[] = WINDOWS ? windowsApps(LINUX_APPS) : LINUX_APPS;

function allPackages(): Package[] {
  return APPS.flatMap((a) => a.editions.map((e) => e.package));
}

function findPackage(ref: PackageRef): Package | undefined {
  return allPackages().find((p) => p.source === ref.source && p.id === ref.id);
}

// ── Search ──────────────────────────────────────────────────────────────────

function score(app: App, text: string): number {
  const q = text.trim().toLowerCase();
  if (!q) return 0.5 + (app.popularity ?? 0) / 2;
  const name = app.name.toLowerCase();
  let s = 0;
  if (name === q) s = 1;
  else if (name.startsWith(q)) s = 0.9;
  else if (name.includes(q)) s = 0.75;
  else if (app.editions.some((e) => e.package.id.toLowerCase().includes(q))) s = 0.6;
  else if ((app.summary ?? "").toLowerCase().includes(q)) s = 0.45;
  else if (app.categories.some((c) => c.toLowerCase().includes(q))) s = 0.3;
  else if ((app.developer ?? "").toLowerCase().includes(q)) s = 0.25;
  if (s === 0) return 0;
  return Math.min(1, s + (app.popularity ?? 0) * 0.08);
}

function restrict(app: App, sources: SourceKind[]): App | null {
  const editions = app.editions.filter((e) => sources.includes(e.package.source));
  if (editions.length === 0) return null;
  return {
    ...app,
    editions,
    installed: editions.some((e) => e.package.installed),
  };
}

export async function system_info(): Promise<SystemInfo> {
  return SYSTEM;
}

export async function sources(): Promise<SourceStatus[]> {
  return SOURCES.map((s) => ({ ...s }));
}

export async function search(query: Query): Promise<SearchResult> {
  await delay(180);
  const wanted = (query.sources ?? SOURCES.map((s) => s.kind)).filter(searchable);
  const apps = APPS.map((a) => restrict(a, wanted))
    .filter((a): a is App => a !== null)
    .map((a) => ({ ...a, relevance: score(a, query.text) }))
    .filter((a) => a.relevance > 0)
    .sort((a, b) => b.relevance - a.relevance || (b.popularity ?? 0) - (a.popularity ?? 0))
    .slice(0, query.limit || 200);
  return { apps, failed: [], searched: wanted };
}

export async function installed(): Promise<SearchResult> {
  await delay(120);
  const wanted = SOURCES.filter((s) => s.available).map((s) => s.kind);
  const apps = APPS.map((a) => restrict(a, wanted))
    .filter((a): a is App => a !== null && a.installed)
    .map((a) => ({ ...a, relevance: 1 }))
    .sort((a, b) => a.name.localeCompare(b.name));
  return { apps, failed: [], searched: wanted };
}

export async function app_details(refs: PackageRef[]): Promise<Package[]> {
  await delay(240);
  const found: Package[] = [];
  for (const ref of refs) {
    const pkg = findPackage(ref);
    if (!pkg) throw new Error(`${sourceLabel(ref.source)} has no package called ${ref.id}. It may have been removed since the search.`);
    found.push(pkg);
  }
  return found;
}

// ── Updates ─────────────────────────────────────────────────────────────────

function updateList(): Update[] {
  const list: Update[] = [];
  for (const app of APPS) {
    for (const e of app.editions) {
      const p = e.package;
      if (!p.installed || !p.installed_version || !p.version || p.version === p.installed_version) continue;
      list.push({
        package: { source: p.source, id: p.id },
        name: app.name,
        kind: p.kind,
        summary: p.summary,
        icon: app.icon,
        from: p.installed_version,
        to: p.version,
        download_size: p.download_size,
        published: p.updated,
        is_self: p.appstream_id === "io.github.spillebulle.brokey",
      });
    }
  }
  return list.sort((a, b) => Number(b.is_self) - Number(a.is_self) || a.name.localeCompare(b.name));
}

let lastChecked = NOW - 40 * 60;

export async function updates(force: boolean): Promise<UpdateList> {
  await delay(force ? 1400 : 600);
  if (force) lastChecked = Math.floor(Date.now() / 1000);
  return { updates: updateList(), failed: [], checked_at: lastChecked };
}

// ── Plans ───────────────────────────────────────────────────────────────────

let planCounter = 0;

function nameOf(ref: PackageRef): string {
  const known = findPackage(ref)?.name;
  if (known) return known;
  // A GitHub release is owner/repo; the repository is the name it goes by.
  return ref.source === "github" ? (ref.id.split("/").pop() ?? ref.id) : ref.id;
}

/** What the AUR source plans for one name: the system brought up to date, a build as the user, the install through the helper. */
function aurBuild(id: string): Step[] {
  const cmd = (program: string, ...args: string[]) => ({ program, args, env: [] as [string, string][], cwd: null });
  const out = `/home/me/.cache/brokey/aur/out/${id}`;
  return [
    { source: "aur", title: "Updating the system before building", command: cmd("pacman", "-Syu", "--noconfirm", "--needed"), needs_root: true, weight: 3 },
    { source: "aur", title: `Fetching ${id}`, command: cmd("git", "clone", "--depth", "1", `https://aur.archlinux.org/${id}.git`, `/home/me/.cache/brokey/aur/${id}`), needs_root: false, weight: 1 },
    { source: "aur", title: `Building ${id}`, command: cmd("makepkg", "--force", "--clean", "--noconfirm"), needs_root: false, weight: 8 },
    { source: "aur", title: `Installing ${id}`, command: cmd("pacman", "-U", "--noconfirm", `${out}/${id}-*.pkg.tar*`), needs_root: true, weight: 2 },
    { source: "aur", title: `Removing the build output of ${id}`, command: cmd("rm", "-rf", "--", out), needs_root: false, weight: 1 },
  ];
}

/** What the Features source plans: DISM from the system directory, never restarting the machine. */
function featureStep(id: string, on: boolean): Step {
  const name = FEATURES.find((f) => f.id === id)?.name ?? id;
  const capability = id.includes("~~~~");
  const verb = capability ? (on ? "/Add-Capability" : "/Remove-Capability") : on ? "/Enable-Feature" : "/Disable-Feature";
  const target = capability ? `/CapabilityName:${id}` : `/FeatureName:${id}`;
  const args = ["/English", "/Online", verb, target, ...(on && !capability ? ["/All"] : []), "/NoRestart"];
  return {
    source: "features",
    title: `${on ? "Turning on" : "Turning off"} ${name}`,
    command: { program: "C:\\Windows\\System32\\dism.exe", args, env: [], cwd: null },
    needs_root: true,
    weight: 6,
  };
}

function stepsFor(op: Op): Step[] {
  const cmd = (program: string, ...args: string[]) => ({ program, args, env: [] as [string, string][], cwd: null });
  if ((op.op === "install" || op.op === "remove") && op.package.source === "features") return [featureStep(op.package.id, op.op === "install")];
  switch (op.op) {
    case "install": {
      const name = nameOf(op.package);
      switch (op.package.source) {
        case "pacman":
          return [{ source: "pacman", title: `Installing ${name} and updating the system`, command: cmd("pacman", "-Syu", "--noconfirm", "--needed", op.package.id), needs_root: true, weight: 3 }];
        case "aur":
          return aurBuild(op.package.id);
        case "flatpak":
          return [{ source: "flatpak", title: `Installing ${name} from Flathub`, command: cmd("flatpak", "install", "-y", "--noninteractive", "--system", "flathub", op.package.id), needs_root: false, weight: 3 }];
        case "github":
          return [
            { source: "github", title: `Downloading ${name}`, command: cmd("brokey", "download", op.package.id), needs_root: false, weight: 2 },
            { source: "github", title: `Installing ${name}`, command: cmd("pacman", "-U", "--noconfirm", `/var/cache/brokey/${op.package.id.replace("/", "-")}.pkg.tar.zst`), needs_root: true, weight: 2 },
          ];
        default:
          return [{ source: op.package.source, title: `Installing ${name}`, command: cmd(op.package.source, "install", op.package.id), needs_root: true, weight: 3 }];
      }
    }
    case "remove": {
      const name = nameOf(op.package);
      const program = op.package.source === "flatpak" ? "flatpak" : op.package.source === "aur" ? "pacman" : op.package.source;
      const args = op.package.source === "flatpak" ? ["uninstall", "-y", "--system", op.package.id] : ["-Rs", "--noconfirm", op.package.id];
      return [{ source: op.package.source, title: `Removing ${name}`, command: cmd(program, ...args), needs_root: op.package.source !== "flatpak", weight: 2 }];
    }
    case "update": {
      const name = nameOf(op.package);
      if (op.package.source === "github") {
        const asset = `${op.package.id.split("/").pop() ?? "release"}-0.2.0-1-x86_64.pkg.tar.zst`;
        return [
          { source: "github", title: `Downloading ${name} 0.2.0`, command: cmd("brokey", "download", op.package.id, asset), needs_root: false, weight: 2 },
          { source: "github", title: `Installing ${name} 0.2.0`, command: cmd("pacman", "-U", "--noconfirm", `/var/cache/brokey/${asset}`), needs_root: true, weight: 2 },
        ];
      }
      if (op.package.source === "aur") {
        return aurBuild(op.package.id);
      }
      if (op.package.source === "flatpak") {
        return [{ source: "flatpak", title: `Updating ${name}`, command: cmd("flatpak", "update", "-y", "--noninteractive", op.package.id), needs_root: false, weight: 3 }];
      }
      return [{ source: op.package.source, title: `Updating ${name}`, command: cmd("pacman", "-S", "--noconfirm", op.package.id), needs_root: true, weight: 3 }];
    }
    case "updateall":
      switch (op.source) {
        case "pacman":
          return [{ source: "pacman", title: "Updating the system", command: cmd("pacman", "-Syu", "--noconfirm"), needs_root: true, weight: 8 }];
        case "aur":
          return aurBuild("bauh");
        case "flatpak":
          return [{ source: "flatpak", title: "Updating Flatpak applications", command: cmd("flatpak", "update", "-y", "--noninteractive"), needs_root: false, weight: 4 }];
        default:
          return [{ source: op.source, title: `Updating ${sourceLabel(op.source)}`, command: cmd(op.source, "update"), needs_root: true, weight: 4 }];
      }
    case "refresh":
      // pacman refreshes without root into the store's cache, so it plans
      // nothing here, as the real source does.
      if (op.source === "pacman") return [];
      return [{ source: op.source, title: `Refreshing ${sourceLabel(op.source)}`, command: cmd(op.source, "update"), needs_root: false, weight: 1 }];
    case "setup":
      // The tool from the distribution first, then what makes it usable; the
      // steps carry the source they set up so the dialog groups them with it.
      switch (op.source) {
        case "flatpak":
          return [
            { source: "flatpak", title: "Installing Flatpak", command: cmd("pacman", "-Syu", "--noconfirm", "--needed", "flatpak"), needs_root: true, weight: 3 },
            { source: "flatpak", title: "Adding Flathub", command: cmd("flatpak", "remote-add", "--if-not-exists", "--system", "flathub", "https://dl.flathub.org/repo/flathub.flatpakrepo"), needs_root: true, weight: 1 },
          ];
        case "snap":
          return [
            ...aurBuild("snapd").map((s) => ({ ...s, source: "snap" as SourceKind })),
            { source: "snap", title: "Starting the snapd service", command: cmd("systemctl", "enable", "--now", "snapd.socket"), needs_root: true, weight: 1 },
            { source: "snap", title: "Linking /snap", command: cmd("ln", "-sfn", "/var/lib/snapd/snap", "/snap"), needs_root: true, weight: 1 },
          ];
        default:
          return [];
      }
    case "clearleftovers":
      return [{ source: "arp", title: "Moving leftovers to the holding area", command: cmd("brokey-clear", op.scan), needs_root: false, weight: 2 }];
    case "restore":
      return [{ source: "arp", title: "Restoring from the holding area", command: cmd("brokey-restore", op.holding), needs_root: false, weight: 1 }];
    case "emptyholding":
      return [{ source: "arp", title: "Emptying the holding area", command: cmd("brokey-empty", op.holding ?? "all"), needs_root: false, weight: 1 }];
    case "forceremove":
      return [{ source: "arp", title: "Removing its folder and registry entry", command: cmd("brokey-force", op.package.id), needs_root: false, weight: 2 }];
    case "startup": {
      // An entry for every user needs Administrator (root on Linux); the user's own does not.
      const found = startupEntryNamed(op.entry)?.entry;
      const name = found?.name ?? "the entry";
      const source: SourceKind = WINDOWS ? "arp" : "pacman";
      return [{ source, title: `${op.on ? "Switching on" : "Switching off"} ${name}`, command: cmd("brokey-startup", op.entry), needs_root: found?.scope === "machine", weight: 1 }];
    }
  }
}

/** "It is installed and Flathub is added first": what a setup does, as the middle of a sentence. */
function setupDoes(kind: SourceKind): string {
  switch (kind) {
    case "flatpak":
      return "It is installed and Flathub is added";
    case "snap":
      return "It is installed and its service is started";
    default:
      return "It is installed";
  }
}

/** The tool a setup brings: "Flatpak" for Flatpak, "snapd" for Snap. */
function toolName(kind: SourceKind): string {
  return kind === "snap" ? "snapd" : sourceLabel(kind);
}

/** "Flatpak is not installed. It is installed and Flathub is added first, then GNU Image Manipulation Program is installed from it." */
function setupNotice(kind: SourceKind, ops: Op[]): string {
  const names = ops.flatMap((o) => (o.op === "install" && o.package.source === kind ? [nameOf(o.package)] : []));
  const tool = toolName(kind);
  if (names.length === 0) {
    const status = SOURCES.find((s) => s.kind === kind);
    return status?.setup?.sentence ?? `${tool} is not installed. ${setupDoes(kind)}.`;
  }
  const list = names.length === 1 ? names[0] : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
  return `${tool} is not installed. ${setupDoes(kind)} first, then ${list} ${names.length === 1 ? "is" : "are"} installed from it.`;
}

function buildPlan(ops: Op[]): Plan {
  planCounter += 1;
  // Steps run in the order the operations were given: a download comes before
  // the install that needs it. The helper is asked for the password once, so
  // root steps need no grouping to share the prompt.
  const steps = ops.flatMap(stepsFor);
  return { id: `plan-${planCounter}`, ops, steps, rebuilds: [] };
}

export async function plan(ops: Op[]): Promise<PlanPreview> {
  await delay(80);
  const unknown = ops.find((o) => "package" in o && o.package.id === UNPLANNABLE_ID);
  if (unknown && "package" in unknown) {
    throw new Error(`${sourceLabel(unknown.package.source)} has no package called ${UNPLANNABLE_ID}. It may have been renamed or dropped; search for it again.`);
  }
  const built = buildPlan(ops);
  const notices: string[] = [];
  const partial = ops.some((o) => o.op === "update" && o.package.source === "pacman");
  const whole = ops.some((o) => o.op === "updateall" && o.source === "pacman");
  if (partial && !whole) {
    notices.push("Arch does not support partial upgrades, so updating any pacman package updates every pacman package. Update all is what runs.");
  }
  for (const op of ops) {
    if (op.op === "setup") {
      notices.push(setupNotice(op.source, ops));
      if ((op.source === "flatpak" || op.source === "snap") && !available(op.source)) {
        notices.push(`Your launcher lists ${sourceLabel(op.source)} applications only after you log out and back in once. Until then, open them from Brokey.`);
      }
    }
  }
  if (built.steps.some((s) => s.command.program === "makepkg")) {
    notices.push("AUR packages are built on this machine as your user. A large build can take several minutes.");
  }
  return { plan: built, notices };
}

// ── Leftovers and the holding area ──────────────────────────────────────────

const MOCK_SCAN = "scan-mock-1";

function discordFindings(pkg: PackageRef): Findings {
  const item = (
    id: string,
    kind: LeftoverItem["kind"],
    location: string,
    size: number | null,
    confidence: LeftoverItem["confidence"],
    reason: string,
  ): LeftoverItem => ({
    id,
    kind,
    location,
    size,
    confidence,
    scope: "user",
    ticked: confidence === "certain" || confidence === "likely",
    reason,
  });
  return {
    scan: MOCK_SCAN,
    package: pkg,
    name: "Discord",
    items: [
      item("item-0", "folder", "C:\\Users\\you\\AppData\\Local\\Discord", 388 * MB, "certain", "It is the application's own install folder."),
      item("item-1", "folder", "C:\\Users\\you\\AppData\\Roaming\\discord", 24 * MB, "likely", "The folder is named after the application."),
      item("item-2", "folder", "C:\\Users\\you\\Documents\\Discord", 12000, "yourdata", "The folder is named after the application and is in Documents, where you keep your own files."),
      item("item-3", "registry_key", "HKCU\\Software\\Discord", null, "likely", "The key is named after the application."),
      item("item-4", "registry_value", "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run | Discord", null, "certain", "It starts a file inside the application's folder."),
      item("item-5", "shortcut", "C:\\Users\\you\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs\\Discord Inc", null, "certain", "The shortcut starts the application."),
    ],
    kept: [
      { location: "C:\\Users\\you\\AppData\\Local\\Squirrel", used_by: "Another application that updates itself the same way" },
      { location: "HKCU\\Software\\Discord Inc", used_by: "Discord PTB" },
    ],
    not_offered_cloud: 0,
    unreadable: 0,
  };
}

const findingsByScan = new Map<string, Findings>();

export async function leftovers_get(scan: string): Promise<Findings | null> {
  await delay(60);
  return findingsByScan.get(scan) ?? null;
}

/** The user saying the uninstaller has finished; the mock never waits for one. */
export async function await_finished(plan: string): Promise<void> {
  if (plans.get(plan)?.state !== "running") throw new Error(`There is no running plan ${plan} to tell. It may have finished already.`);
  finishers.get(plan)?.();
}

/** Resolves a plan's wait for its uninstaller, by plan id. */
const finishers = new Map<string, () => void>();

export async function holding_list(): Promise<HoldingListing> {
  await delay(60);
  if (!LEFTOVERS) return { entries: [], unreadable: [] };
  return {
    entries: [
      { id: "h-discord", name: "Discord", created: new Date((NOW - 2 * DAY) * 1000).toISOString(), size: 412 * MB, items: 5, scope_machine: false, waiting: false, incomplete: false },
      { id: "h-oldapp", name: "Old Application", created: new Date((NOW - 45 * DAY) * 1000).toISOString(), size: 96 * MB, items: 3, scope_machine: true, waiting: true, incomplete: false },
    ],
    unreadable: [],
  };
}

const target = new EventTarget();
const EVENT_NAME = "transaction://event";
const plans = new Map<string, PlanStatus>();
const cancelled = new Set<string>();
/** The step each running plan is in, so a cancel can say whether it has to wait for it. */
const running = new Map<string, Step>();

function emit(event: Event) {
  const status = plans.get(event.plan);
  if (status) {
    status.events.push(event);
    if (event.event === "auth_required") status.state = "authorising";
    if (event.event === "step_started") status.state = "running";
    if (event.event === "plan_finished") {
      status.state = cancelled.has(event.plan) ? "cancelled" : event.ok ? "done" : "failed";
    }
  }
  target.dispatchEvent(new CustomEvent<Event>(EVENT_NAME, { detail: event }));
}

function applyOp(op: Op) {
  if ((op.op === "install" || op.op === "remove") && op.package.source === "features") {
    const f = FEATURES.find((x) => x.id === op.package.id);
    if (f) f.state = op.op === "install" ? "enabled" : "disabled";
    return;
  }
  if (op.op === "startup") {
    const found = startupEntryNamed(op.entry);
    if (found && !found.entry.locked && !found.stubborn) found.entry.on = op.on;
    return;
  }
  switch (op.op) {
    case "install": {
      const p = findPackage(op.package);
      if (p) {
        p.installed = true;
        p.installed_version = p.version;
      }
      break;
    }
    case "remove": {
      const p = findPackage(op.package);
      if (p) {
        p.installed = false;
        p.installed_version = null;
      }
      break;
    }
    case "update": {
      const p = findPackage(op.package);
      if (p) p.installed_version = p.version;
      break;
    }
    case "updateall":
      for (const p of allPackages()) {
        if (p.source === op.source && p.installed) p.installed_version = p.version;
      }
      break;
    case "refresh":
      break;
    case "setup":
      markAvailable(op.source);
      if (!settings.enabled_sources.includes(op.source)) settings.enabled_sources.push(op.source);
      break;
  }
  for (const app of APPS) app.installed = app.editions.some((e) => e.package.installed);
}

function summary(ops: Op[], ok: boolean, failed?: Step): string {
  const setups = ops.flatMap((o) => (o.op === "setup" ? [toolName(o.source)] : []));
  const rest = ops.filter((o) => o.op !== "setup");
  const count = rest.length;
  const kinds = new Set(rest.map((o) => o.op));
  const noun = count === 1 ? "package" : "packages";
  if (!ok) {
    const what = failed ? failed.title.charAt(0).toLowerCase() + failed.title.slice(1) : "the transaction";
    return `${what.charAt(0).toUpperCase() + what.slice(1)} did not finish. ${failed?.command.program ?? "pacman"} said what went wrong in the log. Nothing was changed.`;
  }
  if (count === 1 && rest[0].op === "startup") {
    return rest[0].on ? "Switched on. It will start next time." : "Switched off. It will not start next time.";
  }
  if (count > 0 && rest.every((o) => "package" in o && o.package.source === "features") && kinds.size === 1) {
    return `Turned ${kinds.has("install") ? "on" : "off"} ${count} Windows ${count === 1 ? "feature" : "features"}.`;
  }
  if (setups.length > 0) {
    const tools = setups.join(" and ");
    if (count === 0) return `Set up ${tools}.`;
    if (kinds.size === 1 && kinds.has("install")) return `Set up ${tools} and installed ${count} ${noun}.`;
    return `Set up ${tools} and finished ${count} ${count === 1 ? "operation" : "operations"}.`;
  }
  if (kinds.size === 1 && kinds.has("install")) return `Installed ${count} ${noun}.`;
  if (kinds.size === 1 && kinds.has("remove")) return `Removed ${count} ${noun}.`;
  if (kinds.has("updateall")) return "Everything is up to date.";
  if (kinds.size === 1 && kinds.has("update")) return `Updated ${count} ${noun}.`;
  return `Finished ${count} ${count === 1 ? "operation" : "operations"}.`;
}

function logLines(step: Step): string[] {
  const id = step.command.args[step.command.args.length - 1] ?? "";
  // A setup step speaks as the program it runs, not as the source it sets up.
  const program = step.command.program;
  const voice: SourceKind | "other" =
    program === "pacman" ? "pacman" : program === "makepkg" ? "aur" : program === "flatpak" ? (step.command.args[0] === "remote-add" ? "other" : "flatpak") : "other";
  switch (voice) {
    case "pacman":
      return [
        ":: Synchronising package databases...",
        " extra is up to date",
        "resolving dependencies...",
        "looking for conflicting packages...",
        `Packages (1) ${id}`,
        ":: Retrieving packages...",
        ":: Processing package changes...",
        "checking keys in keyring",
        "loading package files",
        `installing ${id}...`,
        ":: Running post-transaction hooks...",
      ];
    case "aur":
      return [
        `:: Resolving dependencies...`,
        `:: Calculating conflicts...`,
        `:: Calculating inner conflicts...`,
        `Aur (1) ${id}`,
        `:: Downloading PKGBUILDs...`,
        `==> Making package: ${id} (${new Date().toUTCString()})`,
        `==> Retrieving sources...`,
        `==> Validating source files with sha256sums...`,
        `==> Starting build()...`,
        `==> Creating package "${id}"...`,
        `==> Finished making: ${id}`,
        `loading packages...`,
      ];
    case "flatpak":
      return [
        `Looking for matches...`,
        `Installing ${id}`,
        `Installing runtime org.freedesktop.Platform/x86_64/25.08`,
        `Installation complete.`,
      ];
    default:
      return [`${step.command.program} ${step.command.args.join(" ")}`];
  }
}

/** Whether this step is the one that fails: its command names the package called fail-please. */
function fails(step: Step): boolean {
  if (step.command.program === "brokey-clear" && clearFailsLeft > 0) {
    clearFailsLeft -= 1;
    return true;
  }
  return step.command.args.includes(FAIL_ID);
}

async function run(status: PlanStatus) {
  const { plan: p } = status;
  const id = p.id;
  const alive = () => !cancelled.has(id);
  emit({ event: "plan_started", plan: id, steps: p.steps.length });
  if (p.steps.some((s) => s.needs_root)) {
    await delay(300);
    if (!alive()) return;
    emit({ event: "auth_required", plan: id });
    if (HOLD === "auth") await hold();
    await delay(1400);
  }
  const total = p.steps.reduce((sum, s) => sum + s.weight, 0);
  let done = 0;
  for (let i = 0; i < p.steps.length; i += 1) {
    if (!alive()) return;
    const step = p.steps[i];
    running.set(id, step);
    emit({ event: "step_started", plan: id, step: i, title: step.title });
    const lines = logLines(step);
    const known = step.command.program !== "makepkg";
    const failing = fails(step);
    const stopAt = failing ? Math.min(lines.length, 4) : lines.length;
    for (let n = 0; n < stopAt; n += 1) {
      await delay(step.source === "aur" ? 260 : 140);
      if (!alive()) return;
      emit({ event: "log", plan: id, step: i, line: lines[n], stderr: false });
      const within = (n + 1) / lines.length;
      emit({
        event: "progress",
        plan: id,
        step: i,
        fraction: known ? (done + step.weight * within) / total : null,
        message: known ? null : "makepkg is building. No progress is reported for this step.",
      });
      // The picture of the panel mid-plan: part way through the first step, or the first unknown one.
      const midway = n + 1 === Math.ceil(lines.length * 0.6);
      if (midway && ((HOLD === "" || HOLD === "step") && i === 0)) await hold();
      if (midway && HOLD === "unknown" && !known) await hold();
    }
    if (WAITING && LEFTOVERS && i === 0 && p.ops.some((o) => o.op === "remove")) {
      emit({ event: "waiting", plan: id, step: i, message: "Waiting for the uninstaller to finish. Close its window when it is done." });
      await new Promise<void>((resolve) => {
        const poll = window.setInterval(() => {
          if (cancelled.has(id)) done();
        }, 200);
        const done = () => {
          window.clearInterval(poll);
          resolve();
        };
        finishers.set(id, done);
      });
      finishers.delete(id);
      if (!alive()) return;
    }
    if (failing) {
      await delay(200);
      if (!alive()) return;
      const clearing = step.command.program === "brokey-clear";
      const reason = clearing ? "error: access denied" : `error: target not found: ${FAIL_ID}`;
      emit({ event: "log", plan: id, step: i, line: reason, stderr: true });
      emit({ event: "log", plan: id, step: i, line: "error: failed to prepare transaction (target not found)", stderr: true });
      emit({ event: "step_finished", plan: id, step: i, ok: false, message: clearing ? "Brokey could not move one item because Windows refused access. Nothing else was changed." : `${step.command.program} could not find a package called ${FAIL_ID}.` });
      running.delete(id);
      emit({ event: "plan_finished", plan: id, ok: false, message: summary(p.ops, false, step) });
      return;
    }
    done += step.weight;
    emit({ event: "step_finished", plan: id, step: i, ok: true, message: null });
  }
  running.delete(id);
  if (!alive()) return;
  for (const op of p.ops) applyOp(op);
  const removed = p.ops.find((o) => o.op === "remove" || o.op === "forceremove");
  if (LEFTOVERS && removed && (removed.op === "remove" || removed.op === "forceremove")) {
    const found = discordFindings(removed.package);
    findingsByScan.set(found.scan, found);
    emit({ event: "leftovers", plan: id, scan: found.scan, count: found.items.length });
  }
  // DISM exits 3010 for most feature changes, and the runner says so at the end.
  const restart = p.ops.some((o) => "package" in o && o.package.source === "features") ? ` ${RESTART_NOTE}` : "";
  emit({ event: "plan_finished", plan: id, ok: true, message: summary(p.ops, true) + restart });
}

export async function run_plan(ops: Op[]): Promise<PlanStatus> {
  const built = buildPlan(ops);
  const status: PlanStatus = {
    plan: built,
    state: "pending",
    events: [],
    started: Math.floor(Date.now() / 1000),
  };
  plans.set(built.id, status);
  // The runner starts after this call returns, the way the real one spawns a
  // thread: the page always sees the pending status before the first event.
  window.setTimeout(() => {
    void run(status);
  }, 0);
  return { ...status, events: [] };
}

export async function cancel_plan(id: string): Promise<void> {
  const status = plans.get(id);
  if (!status) throw new Error(`There is no running transaction called ${id}.`);
  if (status.state === "done" || status.state === "failed" || status.state === "cancelled") return;
  cancelled.add(id);
  const step = running.get(id);
  if (step?.needs_root) {
    // A root step is not killed half way: the helper lets it finish, then stops.
    const index = status.plan.steps.indexOf(step);
    emit({ event: "progress", plan: id, step: index, fraction: null, message: `${step.command.program} is finishing the current step first. A root step is never stopped half way.` });
    await delay(1200);
  }
  running.delete(id);
  emit({ event: "plan_finished", plan: id, ok: false, message: "Cancelled. Nothing was changed." });
}

export async function active_plans(): Promise<PlanStatus[]> {
  return [...plans.values()].filter((s) => s.state !== "done" && s.state !== "failed" && s.state !== "cancelled");
}

export function onTransactionEvent(handler: (event: Event) => void): () => void {
  const listener = (e: globalThis.Event) => handler((e as CustomEvent<Event>).detail);
  target.addEventListener(EVENT_NAME, listener);
  return () => target.removeEventListener(EVENT_NAME, listener);
}

// ── Drivers and firmware: this machine, as chwd and fwupd report it ─────────

export async function drivers(): Promise<DriversReport> {
  await delay(200);
  return {
    manager: "chwd",
    manager_note: null,
    devices: [
      {
        id: "0000:00:02.0",
        name: "UHD Graphics 630",
        vendor: "Intel Corporation",
        class: "VGA compatible controller",
        profiles: [
          {
            id: "intel",
            name: "intel",
            description: "The kernel's i915 driver with Mesa. What the display runs on when the NVIDIA card is idle.",
            installed: true,
            recommended: true,
            packages: ["mesa", "vulkan-intel", "intel-media-driver", "lib32-mesa", "lib32-vulkan-intel"],
          },
          {
            id: "fallback",
            name: "fallback",
            description: "Mesa only. Use this if the intel profile fails to start a session.",
            installed: false,
            recommended: false,
            packages: ["mesa", "lib32-mesa"],
          },
        ],
      },
      {
        id: "0000:01:00.0",
        name: "GeForce RTX 2070 Mobile",
        vendor: "NVIDIA Corporation",
        class: "VGA compatible controller",
        profiles: [
          {
            id: "nvidia-open-dkms.prime",
            name: "nvidia-open-dkms.prime",
            description: "NVIDIA open kernel modules with PRIME render offload, so the Intel GPU drives the display and the NVIDIA GPU takes the games.",
            installed: true,
            recommended: true,
            packages: ["nvidia-open-dkms", "nvidia-utils", "lib32-nvidia-utils", "nvidia-settings", "egl-wayland", "nvidia-prime", "switcheroo-control"],
          },
          {
            id: "nvidia-open-dkms",
            name: "nvidia-open-dkms",
            description: "NVIDIA open kernel modules driving the display directly.",
            installed: false,
            recommended: false,
            packages: ["nvidia-open-dkms", "nvidia-utils", "lib32-nvidia-utils", "nvidia-settings", "egl-wayland"],
          },
          {
            id: "fallback",
            name: "fallback",
            description: "The nouveau driver from Mesa. No CUDA, no ray tracing, works everywhere.",
            installed: false,
            recommended: false,
            packages: ["mesa", "lib32-mesa"],
          },
        ],
      },
    ],
    firmware_available: true,
    firmware_note: null,
    firmware: [
      {
        id: "adf9b09c46cea62d1b16348b52885bd168430bcc",
        name: "System Firmware",
        vendor: "Intel(R) Client Systems",
        version: "158",
        update_version: "160",
        update_summary: "Fixes a fan curve fault after resume and updates the CPU microcode.",
        update_size: 12.6 * MB,
        needs_reboot: true,
      },
      {
        id: "e11623b2caa18fee292058a5c09ca4e6152f7ecf",
        name: "WDC WDS100T2B0C-00PXH0",
        vendor: "Sandisk",
        version: "211210WD",
        update_version: null,
        update_summary: null,
        update_size: null,
        needs_reboot: true,
      },
    ],
  };
}

// ── Windows features: the reference machine, as WMI reports it ──────────────

const RESTART_NOTE = "Windows needs a restart to finish this change. Restart the computer when it suits you.";

const FEATURES: FeaturesReport["features"] = [
  { id: "Microsoft-Windows-Subsystem-Linux", name: "Windows Subsystem for Linux", summary: "Runs Linux distributions alongside Windows. WSL 2 also needs Virtual Machine Platform.", state: "enabled", well_known: true },
  { id: "VirtualMachinePlatform", name: "Virtual Machine Platform", summary: "The virtualisation WSL 2 and other lightweight virtual machines run on.", state: "enabled", well_known: true },
  { id: "Microsoft-Hyper-V-All", name: "Hyper-V", summary: "Runs full virtual machines on the hypervisor built into Windows, with its manager and PowerShell module.", state: "disabled", well_known: true },
  { id: "Containers-DisposableClientVM", name: "Windows Sandbox", summary: "A throwaway desktop for running something you do not trust. Everything in it is deleted when it closes.", state: "enabled", well_known: true },
  { id: "HypervisorPlatform", name: "Windows Hypervisor Platform", summary: "Lets other virtualisation software, such as VirtualBox, VMware and QEMU, run on the Windows hypervisor.", state: "disabled", well_known: true },
  { id: "NetFx3", name: ".NET Framework 3.5", summary: "Includes .NET 2.0 and 3.0. Older applications ask for it when they start.", state: "absent", well_known: true },
  { id: "OpenSSH.Client~~~~0.0.1.0", name: "OpenSSH client", summary: "The ssh, scp and sftp commands.", state: "enabled", well_known: true },
  { id: "OpenSSH.Server~~~~0.0.1.0", name: "OpenSSH server", summary: "Lets other machines connect to this one over SSH.", state: "absent", well_known: true },
  { id: "Containers", name: "Containers", summary: null, state: "disabled", well_known: false },
  { id: "Containers-HNS", name: "Containers-HNS", summary: null, state: "disabled", well_known: false },
  { id: "Printing-PrintToPDFServices-Features", name: "Microsoft Print to PDF", summary: null, state: "enabled", well_known: false },
  { id: "Printing-XPSServices-Features", name: "Microsoft XPS Document Writer", summary: null, state: "disabled", well_known: false },
  { id: "NetFx4-AdvSrvs", name: ".NET Framework 4.8 Advanced Services", summary: null, state: "enabled", well_known: false },
  { id: "SMB1Protocol", name: "SMB 1.0/CIFS File Sharing Support", summary: null, state: "disabled", well_known: false },
  { id: "TelnetClient", name: "Telnet Client", summary: null, state: "disabled", well_known: false },
  { id: "TFTP", name: "TFTP Client", summary: null, state: "disabled", well_known: false },
  { id: "Windows-Defender-Default-Definitions", name: "Windows-Defender-Default-Definitions", summary: null, state: "absent", well_known: false },
];

export async function features(): Promise<FeaturesReport> {
  await delay(200);
  return { available: true, note: null, features: FEATURES.map((f) => ({ ...f })) };
}

// ── Startup: what starts on the reference machines ──────────────────────────
//
// ?platform=windows reads the Windows list, otherwise the Linux one. Both
// cover every kind the platform has, the locked cases (the system's own, a
// RunOnce, the deny-list, an owner nobody can name), owners with icons, a
// program that is no longer there, a script with its first lines, a delayed
// service and a task the user owns. "Microsoft Teams" switches itself back on,
// so the toast for a read-back that differs can be seen.

interface MockStartup {
  entry: StartupEntry;
  facts: StartupFact[];
  location: string;
  open: string | null;
  running: boolean | null;
  preview: string | null;
  /** The application switches it back on whatever is asked. */
  stubborn?: boolean;
}

const OWN_WINDOWS = "This is part of Windows. Switching it off could stop Windows from starting or signing you in.";
const OWN_LINUX = "The system starts this itself. Switching it off could leave the desktop or the machine without something it needs.";
const RUN_ONCE = "It runs once, at the next sign-in, and then Windows removes it. There is nothing to switch.";
const DENY = "Switching this off could leave you without a network, a login screen or sound.";
const UNKNOWN_OWNER = "Brokey cannot tell who installed this, so it leaves it alone.";
const HAND_WRITTEN = "You or an administrator wrote this by hand, so Brokey does not change it. Open the file to change it yourself.";
const HAND_WRITTEN_KEY = "You or an administrator wrote this by hand, so Brokey does not change it. Copy the key to change it yourself.";
const MISSING = "The program is no longer there.";
const STORE_APP = "Switch this in Windows Settings, under Apps, then Startup.";

/** The installed edition of a mock application: the owner and its icon. */
function ownedBy(key: string): Pick<StartupEntry, "owner" | "icon"> {
  const app = APPS.find((a) => a.key === key);
  const edition = app?.editions.find((e) => e.package.installed);
  if (!app || !edition) return { owner: null, icon: null };
  return { owner: { package: { source: edition.package.source, id: edition.package.id }, name: app.name }, icon: app.icon };
}

function entry(fields: Partial<StartupEntry> & Pick<StartupEntry, "id" | "name" | "command" | "kind" | "when">): StartupEntry {
  return { scope: "user", on: true, system: false, locked: null, owner: null, icon: null, publisher: null, script: null, ...fields };
}

function fact(label: string, value: string, copy = false): StartupFact {
  return { label, value, copy };
}

const HKCU_RUN = "HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const HKLM_RUN = "HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const STARTUP_FOLDER = "C:\\Users\\me\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs\\Startup";

const SYNC_NOTES = [
  "# Pulls the notes repository when I sign in.",
  "$ErrorActionPreference = 'Stop'",
  "Set-Location \"$env:USERPROFILE\\Notes\"",
  "git pull --ff-only",
  "if ($LASTEXITCODE -ne 0) {",
  "    Write-Warning 'The notes could not be pulled.'",
  "}",
].join("\n");

const CONKY = ["#!/bin/sh", "# Wait for the panel, then start conky on the second screen.", "sleep 5", "exec conky -c \"$HOME/.config/conky/right.conf\""].join("\n");

function windowsStartup(): MockStartup[] {
  return [
    {
      entry: entry({ id: "w:run:hkcu:Steam", name: "Steam", command: '"C:\\Program Files (x86)\\Steam\\steam.exe" -silent', kind: "run_key", when: "sign_in", publisher: "Valve Corporation", ...ownedBy("com.valvesoftware.Steam") }),
      facts: [
        fact("Program", "C:\\Program Files (x86)\\Steam\\steam.exe", true),
        fact("Arguments", "-silent"),
        fact("Signed by", "Valve Corp."),
        fact("Version", "10.0.31.20"),
        fact("Description", "Steam Client Bootstrapper"),
        fact("File", "4.3 MB, 2 December 2026"),
      ],
      location: `${HKCU_RUN}, value Steam`,
      open: null,
      running: true,
      preview: null,
    },
    {
      entry: entry({ id: "w:run:hkcu:OBS Studio", name: "OBS Studio", command: '"C:\\Program Files\\obs-studio\\bin\\64bit\\obs64.exe" --minimize-to-tray', kind: "run_key", when: "sign_in", publisher: "OBS Project", ...ownedBy("com.obsproject.Studio") }),
      facts: [fact("Program", "C:\\Program Files\\obs-studio\\bin\\64bit\\obs64.exe", true), fact("Arguments", "--minimize-to-tray"), fact("Signed by", "OBS Project"), fact("Version", "32.2.2")],
      location: `${HKCU_RUN}, value OBS Studio`,
      open: null,
      running: true,
      preview: null,
    },
    {
      entry: entry({ id: "w:folder:user:Bitwarden.lnk", name: "Bitwarden", command: "C:\\Users\\me\\AppData\\Local\\Programs\\Bitwarden\\Bitwarden.exe", kind: "startup_folder", when: "sign_in", on: false, publisher: "Bitwarden Inc.", ...ownedBy("com.bitwarden.desktop") }),
      facts: [fact("Program", "C:\\Users\\me\\AppData\\Local\\Programs\\Bitwarden\\Bitwarden.exe", true), fact("Shortcut", `${STARTUP_FOLDER}\\Bitwarden.lnk`, true), fact("Signed by", "Bitwarden Inc."), fact("Switched off", "3 December 2026, 21:14")],
      location: `${STARTUP_FOLDER}\\Bitwarden.lnk`,
      open: STARTUP_FOLDER,
      running: false,
      preview: null,
    },
    {
      entry: entry({ id: "w:store:Obsidian", name: "Obsidian", command: "Obsidian.exe --startup", kind: "store_app", when: "sign_in", locked: STORE_APP, publisher: "Dynalist Inc.", ...ownedBy("md.obsidian.Obsidian") }),
      facts: [fact("Package", "Dynalist.Obsidian_1.13.7.0_x64__8wekyb3d8bbwe", true), fact("Startup task", "ObsidianStartupTask")],
      location: "HKEY_CURRENT_USER\\Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\SystemAppData\\Dynalist.Obsidian_8wekyb3d8bbwe\\ObsidianStartupTask",
      open: null,
      running: true,
      preview: null,
    },
    {
      entry: entry({ id: "w:run:hkcu:com.squirrel.Teams.Teams", name: "Microsoft Teams", command: '"C:\\Users\\me\\AppData\\Local\\Microsoft\\Teams\\Update.exe" --processStart "Teams.exe" --process-start-args "--system-initiated"', kind: "run_key", when: "sign_in", publisher: "Microsoft Corporation" }),
      facts: [fact("Program", "C:\\Users\\me\\AppData\\Local\\Microsoft\\Teams\\Update.exe", true), fact("Signed by", "Microsoft Corporation"), fact("Version", "1.7.00.13456")],
      location: `${HKCU_RUN}, value com.squirrel.Teams.Teams`,
      open: null,
      running: false,
      preview: null,
      stubborn: true,
    },
    {
      entry: entry({ id: "w:run:hkcu:HPSmartReminder", name: "HP Smart reminder", command: "C:\\Program Files\\HP\\HP Smart\\reminder.exe /tray", kind: "run_key", when: "sign_in" }),
      facts: [fact("Program", `C:\\Program Files\\HP\\HP Smart\\reminder.exe. ${MISSING}`, true), fact("Arguments", "/tray")],
      location: `${HKCU_RUN}, value HPSmartReminder`,
      open: null,
      running: false,
      preview: null,
    },
    {
      entry: entry({ id: "w:folder:user:sync-notes.ps1", name: "sync-notes.ps1", command: 'powershell.exe -NoProfile -WindowStyle Hidden -File "C:\\Users\\me\\Scripts\\sync-notes.ps1"', kind: "startup_folder", when: "sign_in", script: "C:\\Users\\me\\Scripts\\sync-notes.ps1" }),
      facts: [fact("Script", "C:\\Users\\me\\Scripts\\sync-notes.ps1", true), fact("Interpreter", "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe"), fact("Shortcut", `${STARTUP_FOLDER}\\sync-notes.lnk`, true), fact("File", "214 bytes, 28 November 2026")],
      location: `${STARTUP_FOLDER}\\sync-notes.lnk`,
      open: STARTUP_FOLDER,
      running: false,
      preview: SYNC_NOTES,
    },
    {
      entry: entry({ id: "w:task:\\GoogleSystem\\GoogleUpdater\\GoogleUpdaterTaskUser", name: "Google updater", command: '"C:\\Users\\me\\AppData\\Local\\Google\\GoogleUpdater\\131.0.6739.0\\updater.exe" --wake', kind: "task", when: "sign_in", publisher: "Google LLC" }),
      facts: [
        fact("Triggers", "At sign-in, and every hour after"),
        fact("Author", "Google LLC"),
        fact("Runs as", "me"),
        fact("Last run", "16 December 2026, 08:02, finished without error"),
        fact("Program", "C:\\Users\\me\\AppData\\Local\\Google\\GoogleUpdater\\131.0.6739.0\\updater.exe", true),
        fact("Signed by", "Google LLC"),
      ],
      location: "Task Scheduler, \\GoogleSystem\\GoogleUpdater\\GoogleUpdaterTaskUser",
      open: null,
      running: false,
      preview: null,
    },
    {
      entry: entry({ id: "w:runonce:hkcu:ZedFinishUpdate", name: "Finish the Zed update", command: '"C:\\Users\\me\\AppData\\Local\\Programs\\Zed\\zed.exe" --finish-update', kind: "run_once", when: "sign_in", locked: RUN_ONCE, publisher: "Zed Industries", ...ownedBy("dev.zed.Zed") }),
      facts: [fact("Program", "C:\\Users\\me\\AppData\\Local\\Programs\\Zed\\zed.exe", true), fact("Arguments", "--finish-update")],
      location: "HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\RunOnce, value ZedFinishUpdate",
      open: null,
      running: null,
      preview: null,
    },
    {
      entry: entry({ id: "w:run:hklm:Mullvad VPN", name: "Mullvad VPN", command: '"C:\\Program Files\\Mullvad VPN\\Mullvad VPN.exe"', kind: "run_key", when: "sign_in", scope: "machine", publisher: "Mullvad VPN AB", ...ownedBy("net.mullvad.MullvadVPN") }),
      facts: [fact("Program", "C:\\Program Files\\Mullvad VPN\\Mullvad VPN.exe", true), fact("Signed by", "Mullvad VPN AB"), fact("Version", "2026.5.0")],
      location: `${HKLM_RUN}, value Mullvad VPN`,
      open: null,
      running: true,
      preview: null,
    },
    {
      entry: entry({ id: "w:cmd:hkcu", name: "Command Processor AutoRun", command: "doskey /macrofile=C:\\Users\\me\\macros.doskey", kind: "cmd_auto_run", when: "shell_start", locked: HAND_WRITTEN_KEY }),
      facts: [fact("Runs", "Every time cmd starts, not only at sign-in"), fact("Value", "doskey /macrofile=C:\\Users\\me\\macros.doskey", true)],
      location: "HKEY_CURRENT_USER\\Software\\Microsoft\\Command Processor, value AutoRun",
      open: null,
      running: null,
      preview: null,
    },
    {
      entry: entry({ id: "w:psprofile:7:current", name: "Microsoft.PowerShell_profile.ps1", command: "C:\\Users\\me\\Documents\\PowerShell\\Microsoft.PowerShell_profile.ps1", kind: "power_shell_profile", when: "shell_start", locked: HAND_WRITTEN, script: "C:\\Users\\me\\Documents\\PowerShell\\Microsoft.PowerShell_profile.ps1" }),
      facts: [fact("Runs", "Every time PowerShell 7 starts"), fact("File", "1.2 kB, 10 December 2026")],
      location: "C:\\Users\\me\\Documents\\PowerShell\\Microsoft.PowerShell_profile.ps1",
      open: "C:\\Users\\me\\Documents\\PowerShell",
      running: null,
      preview: ["Import-Module posh-git", "Set-PSReadLineOption -EditMode Emacs", "function gs { git status --short }"].join("\n"),
    },
    {
      entry: entry({ id: "w:service:MullvadVPN", name: "Mullvad VPN service", command: '"C:\\Program Files\\Mullvad VPN\\resources\\mullvad-daemon.exe" --run-as-service', kind: "service", when: "boot", scope: "machine", publisher: "Mullvad VPN AB", ...ownedBy("net.mullvad.MullvadVPN") }),
      facts: [
        fact("Start", "Automatic, delayed by about two minutes after the machine starts"),
        fact("Display name", "Mullvad VPN Service"),
        fact("Description", "Keeps the VPN tunnel and the firewall rules in place."),
        fact("Runs as", "LocalSystem"),
        fact("Depended on by", "Nothing"),
        fact("Program", "C:\\Program Files\\Mullvad VPN\\resources\\mullvad-daemon.exe", true),
        fact("Signed by", "Mullvad VPN AB"),
      ],
      location: "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\MullvadVPN",
      open: null,
      running: true,
      preview: null,
    },
    {
      entry: entry({ id: "w:service:Steam Client Service", name: "Steam Client Service", command: '"C:\\Program Files (x86)\\Common Files\\Steam\\steamservice.exe" /RunAsService', kind: "service", when: "boot", scope: "machine", on: false, publisher: "Valve Corporation", ...ownedBy("com.valvesoftware.Steam") }),
      facts: [fact("Start", "Manual. Brokey switched it off from automatic, and switching it on puts that back."), fact("Runs as", "LocalSystem"), fact("Signed by", "Valve Corp.")],
      location: "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\Steam Client Service",
      open: null,
      running: false,
      preview: null,
    },
    {
      entry: entry({ id: "w:task:\\Adobe Acrobat Update Task", name: "Adobe Acrobat Update Task", command: '"C:\\Program Files (x86)\\Common Files\\Adobe\\ARM\\1.0\\AdobeARM.exe"', kind: "task", when: "boot", scope: "machine", publisher: "Adobe Inc." }),
      facts: [fact("Triggers", "When the machine starts, and daily at 18:00"), fact("Author", "Adobe Systems Incorporated"), fact("Runs as", "SYSTEM"), fact("Last run", "15 December 2026, 18:00, finished without error"), fact("Signed by", "Adobe Inc.")],
      location: "Task Scheduler, \\Adobe Acrobat Update Task",
      open: null,
      running: false,
      preview: null,
    },
    {
      entry: entry({ id: "w:run:hklm:SecurityHealth", name: "Windows Security notification icon", command: "%windir%\\system32\\SecurityHealthSystray.exe", kind: "run_key", when: "sign_in", scope: "machine", system: true, locked: OWN_WINDOWS, publisher: "Microsoft Windows" }),
      facts: [fact("Program", "C:\\Windows\\System32\\SecurityHealthSystray.exe", true), fact("Signed by", "Microsoft Windows")],
      location: `${HKLM_RUN}, value SecurityHealth`,
      open: null,
      running: true,
      preview: null,
    },
    {
      entry: entry({ id: "w:service:Audiosrv", name: "Windows Audio", command: "C:\\Windows\\System32\\svchost.exe -k LocalServiceNetworkRestricted -p", kind: "service", when: "boot", scope: "machine", system: true, locked: OWN_WINDOWS, publisher: "Microsoft Windows" }),
      facts: [fact("Start", "Automatic"), fact("Runs as", "NT AUTHORITY\\LocalService"), fact("Depended on by", "AarSvc")],
      location: "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\Audiosrv",
      open: null,
      running: true,
      preview: null,
    },
    {
      entry: entry({ id: "w:task:\\Microsoft\\Windows\\WindowsUpdate\\Scheduled Start", name: "Windows Update scheduled start", command: "C:\\Windows\\System32\\sc.exe start wuauserv", kind: "task", when: "boot", scope: "machine", system: true, locked: OWN_WINDOWS, publisher: "Microsoft Windows" }),
      facts: [fact("Triggers", "When the machine starts")],
      location: "Task Scheduler, \\Microsoft\\Windows\\WindowsUpdate\\Scheduled Start",
      open: null,
      running: false,
      preview: null,
    },
  ];
}

function linuxStartup(): MockStartup[] {
  return [
    {
      entry: entry({ id: "l:autostart:steam.desktop", name: "Steam", command: "/usr/bin/steam-runtime -silent %U", kind: "autostart", when: "sign_in", publisher: "Valve Corporation", ...ownedBy("com.valvesoftware.Steam") }),
      facts: [fact("Program", "/usr/bin/steam-runtime", true), fact("Arguments", "-silent %U"), fact("Comment", "Application for managing and playing games on Steam"), fact("Package", "steam 1.0.0.85-1")],
      location: "/home/me/.config/autostart/steam.desktop",
      open: "/home/me/.config/autostart",
      running: true,
      preview: null,
    },
    {
      entry: entry({ id: "l:autostart:bitwarden.desktop", name: "Bitwarden", command: "/usr/bin/bitwarden-desktop --hidden", kind: "autostart", when: "sign_in", on: false, publisher: "Bitwarden Inc.", ...ownedBy("com.bitwarden.desktop") }),
      facts: [fact("Program", "/usr/bin/bitwarden-desktop", true), fact("Arguments", "--hidden"), fact("Switched off", "Hidden=true in your copy"), fact("Package", "bitwarden 2026.7.2-1")],
      location: "/home/me/.config/autostart/bitwarden.desktop",
      open: "/home/me/.config/autostart",
      running: false,
      preview: null,
    },
    {
      entry: entry({ id: "l:autostart:dropbox.desktop", name: "Dropbox", command: "/usr/bin/dropbox", kind: "autostart", when: "sign_in" }),
      facts: [fact("Program", `/usr/bin/dropbox. ${MISSING}`, true)],
      location: "/home/me/.config/autostart/dropbox.desktop",
      open: "/home/me/.config/autostart",
      running: false,
      preview: null,
    },
    {
      entry: entry({ id: "l:kde-script:start-conky.sh", name: "start-conky.sh", command: "/home/me/.config/autostart-scripts/start-conky.sh", kind: "kde_script", when: "sign_in", script: "/home/me/.config/autostart-scripts/start-conky.sh" }),
      facts: [fact("Script", "/home/me/.config/autostart-scripts/start-conky.sh", true), fact("File", "142 bytes, 30 November 2026")],
      location: "/home/me/.config/autostart/start-conky.sh.desktop",
      open: "/home/me/.config/autostart-scripts",
      running: true,
      preview: CONKY,
    },
    {
      entry: entry({ id: "l:user-unit:syncthing.service", name: "syncthing.service", command: "/usr/bin/syncthing serve --no-browser --no-restart", kind: "user_unit", when: "sign_in", publisher: null }),
      facts: [fact("Description", "Syncthing - Open Source Continuous File Synchronization"), fact("Unit file", "/usr/lib/systemd/user/syncthing.service", true), fact("Enabled by", "/home/me/.config/systemd/user/default.target.wants/syncthing.service")],
      location: "/home/me/.config/systemd/user/default.target.wants/syncthing.service",
      open: "/home/me/.config/systemd/user/default.target.wants",
      running: true,
      preview: null,
    },
    {
      entry: entry({ id: "l:shell:conf.d/ssh-agent.fish", name: "ssh-agent.fish", command: "/home/me/.config/fish/conf.d/ssh-agent.fish", kind: "shell_file", when: "shell_start", locked: HAND_WRITTEN, script: "/home/me/.config/fish/conf.d/ssh-agent.fish" }),
      facts: [fact("Runs", "Every time fish starts"), fact("Starts", "ssh-agent -c")],
      location: "/home/me/.config/fish/conf.d/ssh-agent.fish",
      open: "/home/me/.config/fish/conf.d",
      running: null,
      preview: ["if not set -q SSH_AUTH_SOCK", "    eval (ssh-agent -c)", "end"].join("\n"),
    },
    {
      entry: entry({ id: "l:system-unit:mullvad-daemon.service", name: "mullvad-daemon.service", command: "/usr/bin/mullvad-daemon -v --disable-stdout-timestamps", kind: "system_unit", when: "boot", scope: "machine", publisher: "Mullvad VPN AB", ...ownedBy("net.mullvad.MullvadVPN") }),
      facts: [fact("Description", "Mullvad VPN daemon"), fact("Unit file", "/usr/lib/systemd/system/mullvad-daemon.service", true), fact("Package", "mullvad-vpn-bin 2026.5-1, installed by you")],
      location: "/etc/systemd/system/multi-user.target.wants/mullvad-daemon.service",
      open: "/etc/systemd/system/multi-user.target.wants",
      running: true,
      preview: null,
    },
    {
      entry: entry({ id: "l:system-unit:minecraft.service", name: "minecraft.service", command: "/opt/minecraft/start.sh", kind: "system_unit", when: "boot", scope: "machine", locked: UNKNOWN_OWNER, script: "/opt/minecraft/start.sh" }),
      facts: [fact("Description", "Minecraft server"), fact("Unit file", "/etc/systemd/system/minecraft.service", true), fact("Package", "None. No package owns this file.")],
      location: "/etc/systemd/system/multi-user.target.wants/minecraft.service",
      open: "/etc/systemd/system",
      running: true,
      preview: ["#!/bin/sh", "cd /opt/minecraft", "exec java -Xmx4G -jar server.jar nogui"].join("\n"),
    },
    {
      entry: entry({ id: "l:system-unit:NetworkManager.service", name: "NetworkManager.service", command: "/usr/bin/NetworkManager --no-daemon", kind: "system_unit", when: "boot", scope: "machine", locked: DENY }),
      facts: [fact("Description", "Network Manager"), fact("Package", "networkmanager 1.54.0-1, installed by you")],
      location: "/etc/systemd/system/multi-user.target.wants/NetworkManager.service",
      open: "/etc/systemd/system/multi-user.target.wants",
      running: true,
      preview: null,
    },
    {
      entry: entry({ id: "l:cron:@reboot:mount-backup", name: "mount-backup.sh", command: "@reboot /home/me/bin/mount-backup.sh", kind: "cron_reboot", when: "boot", scope: "machine", locked: HAND_WRITTEN, script: "/home/me/bin/mount-backup.sh" }),
      facts: [fact("Line", "@reboot root /home/me/bin/mount-backup.sh", true)],
      location: "/etc/cron.d/backup",
      open: "/etc/cron.d",
      running: null,
      preview: ["#!/bin/sh", "mount /mnt/backup || logger 'The backup disk is not there.'"].join("\n"),
    },
    {
      entry: entry({ id: "l:timer:fstrim.timer", name: "fstrim.timer", command: "/usr/bin/fstrim --listed-in /etc/fstab:/proc/self/mountinfo --verbose --quiet-unsupported", kind: "timer", when: "boot", scope: "machine", system: true, locked: OWN_LINUX }),
      facts: [fact("Description", "Discard unused filesystem blocks once a week"), fact("Package", "util-linux 2.41.2-1")],
      location: "/etc/systemd/system/timers.target.wants/fstrim.timer",
      open: "/etc/systemd/system/timers.target.wants",
      running: false,
      preview: null,
    },
    {
      entry: entry({ id: "l:system-unit:sddm.service", name: "sddm.service", command: "/usr/bin/sddm", kind: "system_unit", when: "boot", scope: "machine", system: true, locked: DENY }),
      facts: [fact("Description", "Simple Desktop Display Manager"), fact("Package", "sddm 0.21.0-6")],
      location: "/etc/systemd/system/display-manager.service",
      open: "/etc/systemd/system",
      running: true,
      preview: null,
    },
    {
      entry: entry({ id: "l:user-unit:pipewire.service", name: "pipewire.service", command: "/usr/bin/pipewire", kind: "user_unit", when: "sign_in", scope: "machine", system: true, locked: DENY }),
      facts: [fact("Description", "PipeWire Multimedia Service"), fact("Package", "pipewire 1:1.6.2-1")],
      location: "/etc/systemd/user/default.target.wants/pipewire.service",
      open: "/etc/systemd/user/default.target.wants",
      running: true,
      preview: null,
    },
    {
      entry: entry({ id: "l:autostart:xdg-user-dirs.desktop", name: "User folders update", command: "/usr/bin/xdg-user-dirs-update", kind: "autostart", when: "sign_in", scope: "machine", system: true, locked: OWN_LINUX }),
      facts: [fact("Comment", "Update common folders names to match current locale"), fact("Package", "xdg-user-dirs 0.18-2")],
      location: "/etc/xdg/autostart/xdg-user-dirs.desktop",
      open: "/etc/xdg/autostart",
      running: false,
      preview: null,
    },
  ];
}

const STARTUP: MockStartup[] = SYSTEM.platform === "windows" ? windowsStartup() : linuxStartup();

const STARTUP_UNREADABLE: string[] =
  SYSTEM.platform === "windows"
    ? ["14 scheduled tasks could not be read without Administrator."]
    : ["Your crontab could not be read without root.", "Sockets and bluetooth.target are not read in this version."];

function startupEntryNamed(id: string): MockStartup | undefined {
  return STARTUP.find((s) => s.entry.id === id);
}

export async function startup(showSystem: boolean): Promise<StartupReport> {
  await delay(220);
  return {
    available: true,
    note: null,
    entries: STARTUP.filter((s) => showSystem || !s.entry.system).map((s) => ({ ...s.entry })),
    unreadable: [...STARTUP_UNREADABLE],
  };
}

export async function startup_detail(id: string): Promise<StartupDetail> {
  await delay(120);
  const found = startupEntryNamed(id);
  if (!found) throw new Error("This entry is no longer there. It may have been removed since the list was read.");
  return { entry: { ...found.entry }, facts: found.facts.map((f) => ({ ...f })), location: found.location, open: found.open, running: found.running, preview: found.preview };
}

export async function startup_reveal(id: string): Promise<void> {
  await delay(60);
  if (!startupEntryNamed(id)?.open) throw new Error("This entry has no folder to open. Copy where it is registered instead.");
}

// ── Settings ────────────────────────────────────────────────────────────────

let settings: Settings = {
  theme: "dark",
  // A searchable source is wanted even before its tool is here: the search lists it and an install sets it up.
  enabled_sources: SOURCES.filter((s) => s.available || s.searchable).map((s) => s.kind),
  show_packages: false,
  flatpak_scope: "system",
  check_updates_on_start: true,
  self_update_check: true,
  self_update_told: PARAMS.get("told") !== "0",
  update_check_minutes: 60,
  split: [],
  show_system_startup: PARAMS.has("system"),
};

export async function settings_get(): Promise<Settings> {
  return { ...settings, enabled_sources: [...settings.enabled_sources], split: [...settings.split] };
}

export async function settings_set(next: Settings): Promise<Settings> {
  settings = { ...next, enabled_sources: [...next.enabled_sources], split: [...next.split] };
  return settings_get();
}

export async function launch_targets(refs: PackageRef[]): Promise<(string | null)[]> {
  await delay(60);
  return refs.map((ref) => {
    const p = findPackage(ref);
    if (!p || !p.installed || p.kind !== "app") return null;
    if (p.source === "flatpak") return `${p.appstream_id ?? p.name}.desktop`;
    if (p.source === "snap") return `${p.id}_${p.id}.desktop`;
    return `${p.id}.desktop`;
  });
}

export async function open_app(pkg: PackageRef): Promise<void> {
  await delay(150);
  const target = (await launch_targets([pkg]))[0];
  if (!target) throw new Error(`${pkg.id} is not something Brokey can open. It may not be installed, or it has no application to start.`);
}

// ── brokey --show ───────────────────────────────────────────────────────────
//
//   ?show=pacman:steam                    Steam's page, the pacman edition, Remove focused
//   ?show=aur:visual-studio-code-bin      the same for an AUR edition
//   ?show=winget:Valve.Steam              nothing installed matches: Installed with a notice
//
// A reference the window would refuse at the command line is ignored here.
// Resolving follows crates/brokey/src/show.rs: Windows ids fold case, msix
// takes a full name for its family name, everything else is exact.

let showWaiting: PackageRef | null = (() => {
  const text = PARAMS.get("show") ?? "";
  const colon = text.indexOf(":");
  const source = text.slice(0, colon).toLowerCase() as SourceKind;
  const id = text.slice(colon + 1);
  return colon > 0 && id && SOURCE_KINDS.includes(source) ? { source, id } : null;
})();

export async function show_take(): Promise<PackageRef | null> {
  const taken = showWaiting;
  showWaiting = null;
  return taken;
}

function familyName(id: string): string {
  const parts = id.split("_");
  return parts.length === 5 && parts[0] && parts[4] ? `${parts[0]}_${parts[4]}` : id;
}

function sameId(source: SourceKind, wanted: string, have: string): boolean {
  if (source === "msix") return familyName(wanted).toLowerCase() === familyName(have).toLowerCase();
  if (source === "arp" || source === "winget" || source === "choco" || source === "scoop") return wanted.toLowerCase() === have.toLowerCase();
  return wanted === have;
}

export async function show_resolve(reference: PackageRef): Promise<Shown | null> {
  const { apps } = await installed();
  for (const app of apps) {
    const edition = app.editions.find((e) => e.package.installed && e.package.source === reference.source && sameId(reference.source, reference.id, e.package.id));
    if (edition) return { app, edition: { source: edition.package.source, id: edition.package.id } };
  }
  return null;
}

export async function launcher_notices(): Promise<[SourceKind, string][]> {
  await delay(40);
  return [...setUpThisSession].map((kind) => {
    const label = sourceLabel(kind);
    return [kind, `${label} applications are installed but this desktop session started before ${label} was set up, so your launcher does not list them yet. Log out and back in once to see them there; until then, open them from Brokey.`];
  });
}

export async function group_split(pkg: PackageRef): Promise<Settings> {
  const app = APPS.find((a) => a.editions.some((e) => e.package.source === pkg.source && e.package.id === pkg.id));
  if (!app) throw new Error(`${sourceLabel(pkg.source)} has no package called ${pkg.id}, so there is nothing to split.`);
  if (!settings.split.includes(app.key)) settings.split.push(app.key);
  return settings_get();
}

// ── Self-update ─────────────────────────────────────────────────────────────

const SELF_UPDATE: SelfUpdate = {
  current: "0.1.0",
  latest: {
    version: "0.2.0",
    notes:
      "- Brokey updates itself on Windows. Press Update now, and the new version starts by itself when it is in place.\n- An AUR package no longer blocks a system update. Brokey builds the package again in the same go, or says why it cannot.\n- After an update, Brokey names the AUR packages that ask for a library the update took away.\n- **Startup** shows what starts with the machine, and `systemd` units among it.\n- Removing an application on Windows ends with a look at what it left behind.",
    published: NOW - 1 * DAY,
    url: "https://github.com/Spillebulle/Brokey/releases/tag/v0.2.0",
    newer: true,
  },
  installation: { kind: "pacman", package: "brokey", archive: false },
  installation_label: "the brokey package from the AUR",
  remedy: {
    kind: "updates_page",
    source: "aur",
    package: "brokey",
    sentence: "Brokey 0.2.0 is published. This copy updates through the AUR package brokey, which appears in Updates once the AUR has it.",
  },
  error: null,
};

const SELF_ASSET = "brokey-bin-0.2.0-1-x86_64.pkg.tar.zst";

/** The release check as the switch asks: nothing new by default. */
function selfUpdate(): SelfUpdate {
  switch (PARAMS.get("selfupdate")) {
    case "asset":
      return {
        ...SELF_UPDATE,
        installation: { kind: "pacman", package: "brokey-bin", archive: false },
        installation_label: "the brokey-bin package without the Spillebulle archive",
        remedy: {
          kind: "install_asset",
          asset: SELF_ASSET,
          url: `https://github.com/Spillebulle/Brokey/releases/download/v0.2.0/${SELF_ASSET}`,
          installer: "pacmanu",
          sentence: `This machine does not have the Spillebulle archive, so pacman has nothing newer to offer. Brokey will download ${SELF_ASSET} and install it with pacman. That package adds the archive, and pacman keeps Brokey up to date from then on.`,
        },
      };
    case "setup":
      return {
        ...SELF_UPDATE,
        installation: { kind: "msi" },
        installation_label: "the Windows installer package",
        remedy: {
          kind: "run_setup",
          asset: SETUP_ASSET,
          url: `https://github.com/Spillebulle/Brokey/releases/download/v0.2.0/${SETUP_ASSET}`,
          size: 15_204_352,
          sha256: "0".repeat(64),
          sentence: `Brokey will download ${SETUP_ASSET} and install it over this copy.`,
        },
      };
    case "aur":
      return SELF_UPDATE;
    default:
      return { ...SELF_UPDATE, latest: { ...SELF_UPDATE.latest!, version: SELF_UPDATE.current, newer: false }, remedy: null };
  }
}

const SETUP_ASSET = "brokey-setup-0.2.0-x64.exe";

/** The screens of the Windows update, each as the application would word it. */
const SCREENS: Record<string, SelfUpdateScreen> = {
  offer: { phase: "offer" },
  contacting: { phase: "working", line: "contacting GitHub", progress: null, can_stop: true },
  downloading: downloading(0.38),
  unknown: { phase: "working", line: "downloading, 4.0 MB so far", progress: null, can_stop: true },
  checking: { phase: "working", line: "checking the length and the SHA-256 against GitHub's figures", progress: 0.88, can_stop: false },
  stopping: { phase: "working", line: "stopping…", progress: 0.05 + 0.8 * 0.38, can_stop: false },
  done: { phase: "done", seconds: 4, left: 0.8 },
  cancelled: { phase: "done", seconds: null, left: null },
  stopped: { phase: "stopped" },
  failed: {
    phase: "failed",
    message: `Brokey could not download ${SETUP_ASSET}: the connection broke off. The version you are running was left as it was.`,
  },
};

function downloading(share: number): SelfUpdateScreen {
  const mb = (n: number) => (n < 10 ? n.toFixed(1) : n.toFixed(0));
  return { phase: "working", line: `downloading, ${mb(14.5 * share)} MB of 15 MB (${Math.floor(share * 100)}%)`, progress: 0.05 + 0.8 * share, can_stop: true };
}

let updateScreen: SelfUpdateScreen = SCREENS[PARAMS.get("screen") ?? "offer"] ?? SCREENS.offer;
let updateTimer: number | undefined;
const updateListeners = new Set<(screen: SelfUpdateScreen) => void>();

function showScreen(next: SelfUpdateScreen): void {
  updateScreen = next;
  for (const listener of updateListeners) listener(next);
}

/** Show these one after the other, and stop when another button starts something else. */
function playScreens(screens: SelfUpdateScreen[], every: number): void {
  window.clearInterval(updateTimer);
  const left = [...screens];
  updateTimer = window.setInterval(() => {
    const next = left.shift();
    if (next) showScreen(next);
    else window.clearInterval(updateTimer);
  }, every);
}

export async function self_update_screen(): Promise<SelfUpdateScreen> {
  return updateScreen;
}

export function onSelfUpdateScreen(handler: (screen: SelfUpdateScreen) => void): () => void {
  updateListeners.add(handler);
  return () => void updateListeners.delete(handler);
}

export async function self_update_begin(): Promise<void> {
  showScreen(SCREENS.contacting);
  const shares = Array.from({ length: 21 }, (_, i) => downloading(i / 20));
  const count = [5, 4, 3, 2, 1].flatMap((seconds) => Array.from({ length: 5 }, (): SelfUpdateScreen => ({ phase: "done", seconds, left: seconds / 5 })));
  playScreens([...shares, SCREENS.checking, ...count, SCREENS.cancelled], 200);
}

export async function self_update_stop(): Promise<void> {
  showScreen(SCREENS.stopping);
  playScreens([SCREENS.stopped], 400);
}

/** A browser has no Brokey to close, so the countdown ends where Cancel would leave it. */
export async function self_update_close(): Promise<void> {
  await self_update_stay();
}

export async function self_update_stay(): Promise<void> {
  window.clearInterval(updateTimer);
  showScreen(SCREENS.cancelled);
}

export async function self_update_again(): Promise<void> {
  window.clearInterval(updateTimer);
  showScreen(SCREENS.offer);
}

export async function self_update_check(force: boolean): Promise<SelfUpdate> {
  await delay(force ? 900 : 300);
  return selfUpdate();
}

export async function self_update_apply(): Promise<PlanStatus> {
  await delay(60);
  const remedy = selfUpdate().remedy;
  if (remedy?.kind !== "install_asset" && remedy?.kind !== "replace_file") {
    throw new Error("This copy of Brokey updates through the Updates page. Tick brokey-bin there.");
  }
  return run_plan([{ op: "update", package: { source: "github", id: "spillebulle/brokey" } }]);
}
