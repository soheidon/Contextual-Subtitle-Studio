import { useEffect } from "react";
import { BrowserRouter, Routes, Route, useLocation } from "react-router-dom";
import TopBar from "./components/layout/TopBar";
import CharacterDictBuilder from "./components/scraper/CharacterDictBuilder";
import AppLogPanel from "./components/layout/AppLogPanel";
import DramaCharacterScraper from "./components/scraper/DramaCharacterScraper";
import SrtPage from "./components/srt/SrtPage";
import CharacterDict from "./components/dictionary/CharacterDict";
import GlossaryTable from "./components/dictionary/GlossaryTable";
import ProviderConfig from "./components/llm/ProviderConfig";
import TranslatePanel from "./components/translation/TranslatePanel";
import IssueList from "./components/review/IssueList";
import SettingsPanel from "./components/settings/SettingsPanel";
import { TranscribePage } from "./features/transcribe";
import { AutoBatchPage } from "./features/auto-batch";
import { CanonicalEditorPage, SubtitleCreatorPage } from "./features/pipeline";
import { useLlmStore } from "./stores/useLlmStore";
import { useAppLogStore } from "./stores/useAppLogStore";
import { applyAccentTheme, getStoredAccentTheme } from "./lib/theme";
import "./App.css";

function Init() {
  const refresh = useLlmStore((s) => s.refresh);
  useEffect(() => {
    applyAccentTheme(getStoredAccentTheme());
    refresh();
  }, [refresh]);

  // Start Rust→Frontend log bridge once on mount
  useEffect(() => {
    const unlistenPromise = useAppLogStore.getState().startRustListener();
    return () => { unlistenPromise.then((fn) => fn()); };
  }, []);

  return null;
}

function AppShell() {
  const location = useLocation();
  const isSettings = location.pathname.startsWith("/settings");
  const isTranscribe = location.pathname.startsWith("/transcribe");

  return (
    <div className="app-container">
      <TopBar />
      <div className="app-body">
        <main className={`main-content${isSettings ? " settings-mode" : ""}`}>
          <div style={{ display: isTranscribe ? undefined : "none" }}>
            <TranscribePage />
          </div>
          {!isTranscribe && (
            <Routes>
              <Route path="/scrape" element={<DramaCharacterScraper />} />
              <Route path="/" element={<AutoBatchPage />} />
              <Route path="/dict-builder" element={<CharacterDictBuilder />} />
              <Route path="/editor" element={<CanonicalEditorPage />} />
              <Route path="/subtitles" element={<SubtitleCreatorPage />} />
              <Route path="/srt" element={<SrtPage />} />
              <Route
                path="/dictionaries"
                element={
                  <div>
                    <CharacterDict />
                    <div style={{ marginTop: 16 }}><GlossaryTable /></div>
                  </div>
                }
              />
              <Route path="/llm" element={<ProviderConfig />} />
              <Route path="/translate" element={<TranslatePanel />} />
              <Route path="/review" element={<IssueList />} />
              <Route path="/settings" element={<SettingsPanel />} />
            </Routes>
          )}
        </main>
      </div>
      {!isSettings && <AppLogPanel />}
    </div>
  );
}

function App() {
  return (
    <BrowserRouter>
      <Init />
      <AppShell />
    </BrowserRouter>
  );
}

export default App;
