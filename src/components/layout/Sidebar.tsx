import { NavLink, useLocation, useNavigate } from "react-router-dom";
import { FileText, Users, Play, Settings, Mic } from "lucide-react";
import { useSrtStore } from "../../stores/useSrtStore";

const SRT_NAV_DISABLED = true;

const navItems = [
  { to: "/", icon: Users, label: "ドラマ情報統合", exact: true },
  { to: "/transcribe", icon: Mic, label: "文字起こし", exact: undefined },
  { to: "/srt", icon: FileText, label: "英語SRT読込", exact: undefined },
  { to: "/translate", icon: Play, label: "翻訳", exact: undefined },
];

export default function Sidebar() {
  const isLoaded = useSrtStore((s) => s.isLoaded);
  const navigate = useNavigate();
  const location = useLocation();

  return (
    <aside className="sidebar">
      <nav className="sidebar-nav">
        {navItems.map((item) => {
          const isDisabled =
            (SRT_NAV_DISABLED && item.to === "/srt") ||
            (!isLoaded && item.to === "/translate");
          return (
            <NavLink
              key={item.to}
              to={item.to}
              end={item.exact}
              aria-disabled={isDisabled || undefined}
              tabIndex={isDisabled ? -1 : undefined}
              onClick={isDisabled ? (e) => e.preventDefault() : undefined}
              className={({ isActive }) =>
                `sidebar-link${isActive && !isDisabled ? " active" : ""}${isDisabled ? " disabled" : ""}`
              }
            >
              <item.icon size={18} />
              {item.label}
            </NavLink>
          );
        })}
      </nav>
      <div style={{ marginTop: "auto", padding: "0 8px 8px" }}>
        <button
          className="sidebar-link"
          onClick={() => navigate("/settings", { state: { from: location.pathname } })}
          style={{ width: "100%" }}
        >
          <Settings size={18} />
          設定
        </button>
      </div>
    </aside>
  );
}
