import { useEffect, useState, type ReactNode } from "react";
import { NavLink, useNavigate } from "react-router-dom";
import {
  BarChart3,
  BookOpen,
  Bot,
  Bug,
  ChevronsLeft,
  ChevronsRight,
  FolderGit2,
  GitPullRequest,
  LayoutDashboard,
  LogOut,
  Monitor,
  Moon,
  Plug,
  Scale,
  Search,
  Settings,
  Sun,
  Users,
} from "lucide-react";
import type { Me } from "@/api/types";
import { useAiSettings, useLogout } from "@/api/hooks";
import { Avatar, MantisMark } from "../domain";
import { Badge, Kbd, Menu, MenuContent, MenuItem, MenuLabel, MenuSeparator, MenuTrigger, Tooltip } from "../ui";
import { useTheme } from "@/hooks/useTheme";
import { isTypingTarget } from "@/hooks/useHotkeys";
import { cn } from "@/lib/format";
import { CommandPalette } from "./CommandPalette";

const NAV: Array<{ to: string; label: string; icon: typeof LayoutDashboard; end?: boolean }> = [
  { to: "/", label: "Overview", icon: LayoutDashboard, end: true },
  { to: "/repos", label: "Repositories", icon: FolderGit2 },
  { to: "/pulls", label: "Pull Requests", icon: GitPullRequest },
  { to: "/issues", label: "Issues", icon: Bug },
  { to: "/knowledge", label: "Knowledge Base", icon: BookOpen },
  { to: "/analytics", label: "Analytics", icon: BarChart3 },
  { to: "/rules", label: "Rules", icon: Scale },
  { to: "/team", label: "Team", icon: Users },
  { to: "/integrations", label: "Integrations", icon: Plug },
  { to: "/settings", label: "Settings", icon: Settings },
];

const COLLAPSE_KEY = "mantis.sidebar.collapsed";

/** Wide screens: persisted preference (default expanded). Below 1200px: collapsed unless expanded this session. */
function useCollapsed(): [boolean, (v: boolean) => void] {
  const [widePref, setWidePref] = useState<boolean>(() => {
    try {
      return localStorage.getItem(COLLAPSE_KEY) === "1";
    } catch {
      return false;
    }
  });
  const [narrowExpanded, setNarrowExpanded] = useState(false);
  const [narrow, setNarrow] = useState(() => typeof window !== "undefined" && window.innerWidth < 1200);
  useEffect(() => {
    const fn = () => setNarrow(window.innerWidth < 1200);
    window.addEventListener("resize", fn);
    return () => window.removeEventListener("resize", fn);
  }, []);
  const collapsed = narrow ? !narrowExpanded : widePref;
  const set = (v: boolean) => {
    if (narrow) setNarrowExpanded(!v);
    else {
      setWidePref(v);
      try {
        localStorage.setItem(COLLAPSE_KEY, v ? "1" : "0");
      } catch {
        /* ignore */
      }
    }
  };
  return [collapsed, set];
}

export function AppShell({ me, children }: { me: Me; children: ReactNode }) {
  const [collapsed, setCollapsed] = useCollapsed();
  const [paletteOpen, setPaletteOpen] = useState(false);

  useEffect(() => {
    const fn = (e: KeyboardEvent) => {
      if ((e.key === "/" && !isTypingTarget(e.target) && !e.metaKey && !e.ctrlKey) || (e.key === "k" && (e.metaKey || e.ctrlKey))) {
        if (document.querySelector("[role=dialog]")) return;
        e.preventDefault();
        setPaletteOpen(true);
      }
    };
    window.addEventListener("keydown", fn);
    return () => window.removeEventListener("keydown", fn);
  }, []);

  return (
    <div className="flex h-full">
      <a href="#main" className="sr-only focus:not-sr-only focus:absolute focus:z-50 focus:m-2 focus:rounded focus:bg-panel focus:px-3 focus:py-1.5">
        Skip to content
      </a>
      <aside className={cn("flex shrink-0 flex-col border-r border-border bg-subtle transition-[width] duration-100", collapsed ? "w-[52px]" : "w-[216px]")} aria-label="Primary">
        <div className={cn("flex h-12 items-center gap-2 border-b border-border", collapsed ? "justify-center" : "px-3.5")}>
          <MantisMark className="h-6 w-6 shrink-0" />
          {!collapsed && (
            <div className="min-w-0">
              <div className="text-sm font-semibold tracking-tight leading-4">MANTIS</div>
              {me.org && <div className="truncate text-2xs text-fg-muted leading-4">{me.org.name}</div>}
            </div>
          )}
        </div>
        <nav className="flex-1 overflow-y-auto py-2">
          <ul className="space-y-px px-2">
            {NAV.map((n) => (
              <li key={n.to}>
                <Tooltip content={collapsed ? n.label : null} side="right">
                  <NavLink
                    to={n.to}
                    end={n.end}
                    className={({ isActive }) =>
                      cn(
                        "flex h-8 items-center gap-2.5 rounded text-sm",
                        collapsed ? "justify-center px-0" : "px-2.5",
                        isActive ? "bg-panel text-fg font-medium border border-border shadow-[0_1px_0_rgba(0,0,0,0.02)]" : "text-fg-muted hover:bg-muted hover:text-fg border border-transparent",
                      )
                    }
                  >
                    {({ isActive }) => (
                      <>
                        <n.icon className={cn("h-4 w-4 shrink-0", isActive && "text-accent")} />
                        {!collapsed && <span className="truncate">{n.label}</span>}
                      </>
                    )}
                  </NavLink>
                </Tooltip>
              </li>
            ))}
          </ul>
        </nav>
        <button
          onClick={() => setCollapsed(!collapsed)}
          className={cn("flex h-9 items-center gap-2 border-t border-border text-xs text-fg-muted hover:text-fg", collapsed ? "justify-center" : "px-4")}
          aria-label={collapsed ? "Expand sidebar" : "Collapse sidebar"}
        >
          {collapsed ? <ChevronsRight className="h-4 w-4" /> : <><ChevronsLeft className="h-4 w-4" /> Collapse</>}
        </button>
      </aside>
      <div className="flex min-w-0 flex-1 flex-col">
        <TopBar me={me} onSearch={() => setPaletteOpen(true)} />
        <main id="main" className="min-h-0 flex-1 overflow-y-auto" tabIndex={-1}>
          {children}
        </main>
      </div>
      {paletteOpen && <CommandPalette open={paletteOpen} onOpenChange={setPaletteOpen} />}
    </div>
  );
}

function TopBar({ me, onSearch }: { me: Me; onSearch: () => void }) {
  const { pref, cycle } = useTheme();
  const ai = useAiSettings();
  const logout = useLogout();
  const nav = useNavigate();
  const realProviders = ai.data?.providers.filter((p) => p.id !== "mock" && p.configured) ?? [];
  const mockOnly = ai.isSuccess && realProviders.length === 0;
  const ThemeIcon = pref === "dark" ? Moon : pref === "light" ? Sun : Monitor;

  return (
    <header className="flex h-12 shrink-0 items-center gap-3 border-b border-border bg-panel px-4">
      <button
        onClick={onSearch}
        className="flex h-8 w-full max-w-[420px] items-center gap-2 rounded border border-border bg-subtle px-2.5 text-sm text-fg-subtle hover:border-border-strong"
        aria-label="Search (press /)"
      >
        <Search className="h-4 w-4" />
        <span className="flex-1 text-left">Search repositories, pull requests, findings…</span>
        <Kbd>/</Kbd>
      </button>
      <div className="ml-auto flex items-center gap-2">
        {mockOnly && (
          <Tooltip content="No AI provider is configured on the server. Model steps use the deterministic mock provider — not real model analysis. Configure ANTHROPIC_API_KEY or GEMINI_API_KEY on the server.">
            <NavLink to="/settings#ai">
              <Badge tone="medium" className="!h-6 !px-2">
                <Bot className="h-3.5 w-3.5" />
                Mock AI
              </Badge>
            </NavLink>
          </Tooltip>
        )}
        <Tooltip content={`Theme: ${pref}`}>
          <button onClick={cycle} className="inline-flex h-8 w-8 items-center justify-center rounded text-fg-muted hover:bg-muted hover:text-fg" aria-label={`Theme: ${pref}. Click to change.`}>
            <ThemeIcon className="h-4 w-4" />
          </button>
        </Tooltip>
        <Menu>
          <MenuTrigger asChild>
            <button className="flex h-8 items-center gap-2 rounded px-1.5 hover:bg-muted" aria-label="User menu">
              <Avatar src={me.user.avatar_url} login={me.user.login} size={22} />
              <span className="hidden text-sm xl:inline">{me.user.login}</span>
            </button>
          </MenuTrigger>
          <MenuContent>
            <MenuLabel>
              {me.user.name ?? me.user.login} · {me.role}
            </MenuLabel>
            {me.org && <div className="px-2 pb-1 text-xs text-fg-muted">{me.org.name}</div>}
            <MenuSeparator />
            <MenuItem icon={<Settings className="h-3.5 w-3.5" />} onSelect={() => nav("/settings")}>
              Settings
            </MenuItem>
            <MenuItem icon={<Users className="h-3.5 w-3.5" />} onSelect={() => nav("/team")}>
              Team
            </MenuItem>
            <MenuSeparator />
            <MenuItem icon={<LogOut className="h-3.5 w-3.5" />} onSelect={() => logout.mutate(undefined, { onSettled: () => nav("/login") })}>
              Sign out
            </MenuItem>
          </MenuContent>
        </Menu>
      </div>
    </header>
  );
}
