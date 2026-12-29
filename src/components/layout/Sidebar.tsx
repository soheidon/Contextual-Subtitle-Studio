import { NavLink, useLocation, useNavigate } from "react-router-dom";
import { FileText, Users, Play, Settings, Mic } from "lucide-react";
import { useSrtStore } from "../../stores/useSrtStore";

const navItems = [
  { to: "/", icon: Users, label: "ドラマ情報統合", exact: true },
  { to: "/transcribe", icon: Mic, label: "文字起こし", exact: undefined },
  { to: "/srt", icon: FileText, label: "SRT読み込み", exact: undefined },
  { to: "/translate", icon: Play, label: "翻訳", exact: undefined },
];

export default function Sidebar() {
  const isLoaded = useSrtStore((s) => s.isLoaded);
  const navigate = useNavigate();
  const location = useLocation();

  return (
    <aside className="sidebar">
      <nav className="sidebar-nav">
        {navItems.map((item) => (
          <NavLink
            key={item.to}
            to={item.to}
            end={item.exact}
            className={({ isActive }) =>
              `sidebar-link${isActive ? " active" : ""}${!isLoaded && item.to === "/translate" ? " disabled" : ""}`
            }
          >
            <item.icon size={18} />
            {item.label}
          </NavLink>
        ))}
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
