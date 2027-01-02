# Contextual Subtitle Studio

中国語・広東語・韓国語のドラマ動画から、**日本語字幕（SRT / ASS）を作成する Windows 用デスクトップアプリ**です。  
最大の強みは、**2 つの音声認識（ASR）エンジンを組み合わせて高精度な文字起こし（正本）を作成できる点**です。2 つの認識結果と音声のタイムスタンプ合わせで整えた正本をもとに、AI によるテキスト補正・日本語翻訳・文字数調整・字幕出力までを一貫して行えます。

## 主な機能

### 画面構成（メインメニュー）
- **連続字幕作成**: フォルダ内の動画を複数選択し、文字起こし → 時刻合わせ → LLM 補正 → 日本語翻訳 → 日本語コンパクト化 → SRT/ASS 保存までを連続実行
- **文字起こし**: 単体ファイルでの文字起こし・時刻合わせおよびハンドオフバンドル出力
- **正本編集**: 時刻合わせ済みテキストの確認・編集・補正履歴管理
- **字幕作成**: 翻訳・コンパクト化・字幕ファイル（SRT / ASS）出力
- **設定**: 原語／日本語別の最終保存先（2 ボタン重複選択）、一時ファイル削除タイミング、アクセントテーマ（Cobalt Blue / Burnt Orange）、ASR API / LLM プロバイダ・CLI ツール設定

### クラウド引き渡しモード（ハンドオフ）
GPU PC と別 PC で作業を分担できます（動画・音声ファイルは同期フォルダへコピーせず、JSON バンドルのみ受け渡します）。
- **通常**: この PC で全工程を実行
- **引き渡し**: ASR と時刻合わせまで実行し、同期フォルダ（Google Drive / OneDrive / Dropbox 等）へ JSON バンドルを出力
- **引き受け**: 別 PC でバンドルを読み込み、LLM 補正 → 翻訳 → コンパクト化 → 字幕出力を実行（Docker・ASR・動画不要）
  - セクション 6 内で、原語・日本語それぞれ **「引き受けフォルダ」「元の動画フォルダ」の 2 ボタン重複選択** が可能（両方 ON で両方へ保存、最低 1 つ有効）
  - セクション 6 内の **「元動画フォルダ」** 入力欄・フォルダ選択ボタンは、セクション 1（`1. 動画フォルダ & 対象選択`）と双方向リンク

### 文字起こし（音声認識）とタイムスタンプ合わせ
自分の PC（Docker）上で動画の音声を文字起こしし、**セリフの表示タイミング（開始・終了時刻）を音声にぴったり合わせます**。
- **対応言語**: 中国語（`zh-CN`）・広東語（`yue-Hant-HK`）・韓国語（`ko-KR`）
- **2 つの音声認識エンジンの併用（最大の強み）**: 2 つのエンジンで文字起こしした結果を組み合わせ、基準（アンカー）と音声の時刻合わせを行うことで、単一エンジンより高精度な正本を作成できます（1 つのエンジンだけでも実行可能）
- 搭載エンジン（`runtime/`・Docker 実行）：
  - `qwen3-asr` / `qwen3-asr-ko`
  - `firered-asr2-aed`
  - `glm-asr-nano`
  - `cohere-transcribe2`
  - `whisper-medium-komixv2`
  - `forced-aligner`（セリフと音声の時刻を精密に合わせる専用モデル）
- AI 補正でテキストが変わった箇所の、時刻の合わせ直しに対応

### AI 補正・日本語翻訳・コンパクト化
- **Ollama / CLI（3 種類）/ API に対応**（工程ごとに個別に指定可能）：
  - **Ollama**（ローカル LLM）
  - **CLI（3 種類）**: **Codex CLI** / **DeepSeek Harness** / **Antigravity CLI**
  - **API**: OpenAI / Anthropic / Google Gemini / DeepSeek 等
- **日本語コンパクト化**: CPS（文字/秒）上限に基づき超過セリフを圧縮

### CLI（`css-cli`）
- サブコマンド: `run` / `status` / `benchmark` / `doctor`
- `css-cli` は Tauri v2 の `externalBin`（sidecar）として**インストーラーに同梱**されます（`v0.10.3` 以降、単体 `css-cli.exe` の配布は廃止）。
- 引き受けモード用の `--from-handoff`、`--output-video-dir`、`--output-dest-src`、`--output-dest-jp`、`--no-video-dir-export` に対応

### アプリ内自動更新（Tauri v2 Updater）
- ヘッダー右側の時計アイコンをクリックすると、GitHub Releases の `latest.json` を参照して更新確認を実行
- 更新検出時は「アップデートがあります」ボタンへ切り替わり、ダウンロード進捗表示・minisign 署名検証・インストール・自動再起動まで実行
- 更新確認・設定確認・適用時のエラーおよび状態遷移は、アプリ内ログ（ソース: `アップデーター`）に記録

## インストール（Windows）

[GitHub Releases](https://github.com/soheidon/Contextual-Subtitle-Studio/releases/latest) から最新のインストーラー（`Contextual.Subtitle.Studio_*_x64-setup.exe`）をダウンロードして実行してください。  
`css-cli.exe` はインストーラーに同梱されているため、単体でダウンロードする必要はありません。

## License

MIT — see [LICENSE](./LICENSE) for details.
