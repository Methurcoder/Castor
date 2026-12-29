# Castor の段階的な Rust 化（2026-12-26 改訂）

Castor の共通部分・計算部分・パイプライン・保存形式を、画面（Mac の SwiftUI / Windows の Win32・WebView2）と
OS 固有の薄いアダプタを残して、段階的に Rust へ移す。11/11 の「最初から Tauri に移る」計画
（`Castor-3D-lab/runs/seethrough/RUST_PLAN.md`）は使わない。

この文書は計画と、フェーズ5の最終ゲートまでの実測結果。「未計測」「見込み」と書いたものは実測ではない。

## 1. 方針

- **最終的に Rust へ移す範囲**: UI・Metal・OS 固有 API・モデル実行エンジンを除き、原則すべて Rust にする。
  画像処理、リギング、物理、モーション、保存形式、会話、通信、セットアップ、更新処理も対象。
- **残すもの**: Mac の SwiftUI / AppKit、Windows の Win32 / WebView2、Metal / MSL、OS 固有の権限・音声・カメラ API。
  プラットフォーム固有コードは可能な限り薄いアダプタにする。
- **比べる基準**: コミット `14d2755`（枝 `claude/in-app-setup`）。公開版の v1.1.1 ではない。
  公開版には、このあと直したバグが残っている。Rust 版と `14d2755` の Swift 版で動きが違うときは Swift 版に合わせる。
  Rust の枝（`origin/claude/rust-core`）は古く、動きの調整も別系統。
- **モデル実行（Core ML / Vision / ONNX Runtime）**: Core ML と Vision は Mac の薄いアダプタとして残し、
  Windows は ONNX Runtime。前後処理と推論の流れは Rust に集約する。実行エンジンの共通化は性能・メモリ・品質を比べてから判断し、
  ANE や GPU の利点を失わない。
- **ローカル通信（LM Studio / Ollama / Codex / Claude）**: Rust に集約する。接続管理、ストリーミング、キャンセル、
  プロトコル解析、エージェントの状態管理を共通化する。localhost 限定、リダイレクト拒否、操作ごとの承認は今のまま守る。
- **インターネットの通信（GitHub / Hugging Face からの取得）**: 通信そのものは OS 側（URLSession / WinHTTP）に残す。
  証明書とプロキシの扱いがあるため。受け取ったあとの検証・展開・配置は Rust にする。
- **Swift フォールバック**: 移行期間中は維持する。モジュール単位で Rust 版を既定にし、互換性・品質・性能を確認したあとに
  旧実装を削除する。`CASTOR_RUST_CORE` は移行期間中だけ使い、完全移行後に廃止する。
- **Mac アプリへの Rust 導入時期**: 最初から導入する。Mac を主な開発・実機検証環境とし、Windows は CI のビルドとテストを中心に検証する。
- **外部 crate**: 許可リスト制。`serde`、`serde_json`、`plist`、`png`、`flate2`、`sha2`、`unicode-segmentation`
  （2026-12-29 本人許可）は利用してよい。それ以外は理由・ライセンス・依存の数を書いて本人に確認する。
  `tokio` のような大きな枠組みは避ける。使うときは版を `=` で固定し（`CastorCoreRS/Cargo.toml` の
  `[workspace.dependencies]` と `Cargo.lock`）、`THIRD_PARTY_NOTICES.md` へ同じ変更で全文を追記する。
- **panic / FFI**: `panic = "unwind"` とし、FFI 境界と非同期ワーカーで `catch_unwind` を使う。
  通常のエラーは `Result` / 状態コードで処理する。panic したハンドルは再利用せず、`destroy` だけは必ず動くようにする。
  メモリ不足とスタックあふれは `catch_unwind` で防げないので、サイズの上限と `try_reserve` を併用する。
- **互換性**: 保存形式、保存キー（`Pomegranate.*` を含む）、bundle ID（`dev.pomegranate.prototype`）、`CastorPet.json`、
  旧ファイルの fallback を変えない。既存ユーザーのキャラクターと設定を失わない。Castor と Castor Setup の統合も今の動きを保つ。
- **品質の合格条件**: `14d2755` からの退行を認めない。整数の出力は完全一致。浮動小数点は、今ビット一致しているものはビット一致を保つ。
  緩めるときは、部品ごとに許す差と理由を文書に書き、本人に確認する。PNG などはエンコード後のバイトではなくデコード後の画素で比べる。
  GIF は今バイト一致しているのでそれを保つ。
- **性能の合格条件**: 同じ入力・同じ手順で、時間・ピークメモリ・コピー回数を測り、`14d2755` より悪くしない。
  「速くなること」は条件にしない（11/29 の計測で速くなったのは GIF と Windows の描画だけで、作成と動きの計算は変わらなかった）。
- **禁止**: 既存機能を削って移行を成立させること、テストを消す・緩めて通すこと、確認していないものを「完了」と書くこと。

## 2. 守ること

- **push・Release・公開設定の変更をしない。** 必要になったら本人に頼む。Windows の CI は push で動くので、結果待ちの項目として書く。
- **作業場所は新しい worktree だけ。** `~/開発/Castor`、`~/開発/Castor-inapp`、ほかの `Castor-*` フォルダーのファイルは変更しない。
- `git stash` を使わない（全 worktree で共有される）。`git add -A` を使わず、ファイル名を指定する。`git worktree prune` をしない。
- コミットは内容ごとに分ける。英語の件名1行と短い説明。`Co-Authored-By` などの署名行は付けない。
- 秘密情報（トークン、鍵）、個人のパス（`/Users/<名前>`）、ユーザーの絵をコミットしない。
- crate やツールチェーンのダウンロードは、名前・取得元・大きさを書いて本人に確認してから行う。
- ディスクの空きは約17GB。`CastorCoreRS/target` と `.build` は、自分の作業場所の分だけ、終わったら消す。
- CI のアクションはコミット ID で固定する。Rust の版は `1.100.1`。
- 開発での検査と、実機・GUI での確認を分けて書く。Windows で実際に動かしていないものを「完了」と呼まない。
- push・Release の前には必ず本人に声をかける。

## 3. 共通の作り

| もの | 場所 |
|---|---|
| Rust の部品（crate） | `CastorCoreRS/<部品名>/`。中身だけの普通の Rust（`castor-gif`、`castor-raster`、`castor-rig`、`castor-motion`、`castor-player`、`castor-format`、`castor-infer`、フェーズ5で `castor-conversation` と `castor-install`）。`castor-format::json` がフェーズ5以降の共通 JSON 読み書き |
| C の窓口 | `CastorCoreRS/castor-ffi` だけが静的ライブラリ（`castor_core`）。全部の C 関数をここに置き、アプリに Rust の標準ライブラリが1つだけ入るようにする |
| C の取り決め（ヘッダー） | `CastorCoreRS/include/*.h`（`castor_core.h` がまとめ）。`scripts/build-castor-core-rs.py` が `Arils/Sources/CCastorCore/` へ写す |
| SwiftPM の C ターゲット | `Arils` パッケージの `CCastorCore`。`CASTOR_RUST_CORE=1` のとき（または静的ライブラリが置いてあり `CASTOR_RUST_CORE` 未設定のとき）存在し、`CASTOR_RUST_CORE=0` で外せる。`CastorDesktop` は Arils の product として使う。Xcode（Mac アプリ）は変数を設定しないので、置いてある静的ライブラリをリンクする |
| 切り替え | `ArilsCore` の `CoreBackend`（`.automatic` / `.swift` / `.rust`）と `CoreModule`。`.automatic` は `CoreModule.rustByDefault` に入っているモジュールだけ Rust（フェーズ4で6件足して40件、うち Rust 既定は全40件。フェーズ5で19件を足し、全59件。A-1〜A-9 と B-1〜B-6 を追加して既定は55件、C の4件は既定オフのまま）。`.swift` は常に Swift、`.rust` は常に Rust。Debug と `-DCASTOR_RUST_COMPARE` の Release だけ `CASTOR_RUST_MODULES` で既定を置き換えられる（空文字なら全部オフ）。通常の Release とアプリは環境を読まない |
| Swift の包み | 今の Swift ファイルの中。Rust がエラーを返したら Swift 版へ切り替えて続け、状態を持つもの（モーション、描画）は切り替えをログに残す |
| Rust 単体のテスト | 各 crate の `tests` と `castor-ffi` の `#[cfg(test)]`。Swift 版で作った正解データ（golden）と比べる |
| 同じ出力のテスト | 各 Swift テストターゲットの中。`#if CASTOR_RUST_CORE` のときだけ動く。不一致は `withKnownIssue` で理由を付けて残す |
| 取り決めの静的検査 | `scripts/tests/test_castor_core_rs.py`。ヘッダーと書き出し関数の一致、全 FFI 関数が `castor_ffi!` マクロを通ること、外部 crate の許可リスト、切り替えの既定が承認済みリストと一致すること、`CASTOR_RUST_COMPARE` が配布ビルドに入らないこと、CI の固定を検査する |

境界の約束:
- 呼び出しはまとめる。1フレームに何百回も Rust を呼ばず、「1フレーム分を1回」で渡す。
- メモリの持ち主をはっきりさせる。Rust が作ったものは Rust の解放関数で解放する（`castor_gif_buffer_free` など）。
- **FFI の境界を unwind が越えない。** すべての C 関数は `castor_ffi!` マクロが `catch_unwind(AssertUnwindSafe(...))` で包み、
  panic は `CASTOR_INTERNAL_ERROR`（値を返す関数は `0` / null）に変換する。通常のエラーは全部状態コードで返す。
- 使い回すハンドル（GIF、モーション、変形、ラスタライザ、テクスチャ、レイヤー）は「壊れた」印を持ち、panic のあとの呼び出しは即エラーを返す。
  解放（`*_destroy`）だけは壊れたハンドルでも必ず動く。
- 出力ポインタは、検証と計算が成功したあとにだけ書く。
- 静的ライブラリは Git 管理外なので、ABI の版番号（`CASTOR_CORE_ABI_VERSION` / `castor_core_abi_version()`）を Swift のテストで比べる。
- Rust の版は `CastorCoreRS/rust-toolchain.toml` と CI で `1.100.1` に固定する。

## 4. 全体のフェーズ

順番は、すでに Rust 版があってユーザーのデータに触れない「計算」を先にし、失敗するとキャラクターを失う「保存形式」を後にした。

| フェーズ | 中身 | 特に気をつけること |
|---|---|---|
| 0 | 土台の合流、切り替え、panic、基準データ | `14d2755` を基準に既存の Rust ブランチを取り込み、全モジュールを既定でオフにする。panic を FFI 境界で捕まえ、比較テストと基準データを残す |
| 1 | `castor-motion` `castor-player` `castor-raster` `castor-gif` を今の Swift 版に追いつかせ、一致したものからオン | Rust 側に無いもの（`TugLayer`、`BlinkFade`、`SurfacePatch`、`SurfaceGrip`、`ClothGrip`、`clothPinch`、部品ごとの重力）を移植する。Mac では画面での確認も必要（2026-12-27 に下のフェーズ1の節を実施） |
| 2 | `castor-format` / `castor-core`（保存形式とデータの型） | **まず読むだけ。** 書き込みは Swift に残す。下の注意を参照 |
| 3 | `castor-image` / `castor-rig`（画像処理とリギング） | 口の形、髪、顔の推定は基準側が新しい。NaN・負のサイズ・ゼロ除算のテストを付ける |
| 4 | `castor-infer`（推論の前後処理、See-through のパーツ分解） | `ArilsPartInference` 約3,000行は 11/29 のあとに増えた。モデルの実行は OS 側 |
| 5 | `castor-conversation` と `castor-install` | 取消と失敗を区別する。`downloadFailed(0)` を取消扱いにしない。Windows の UI ブリッジはここで決める |
| 6 | Swift 版の削除 | 1回の Release で問題がないことを確かめ、本人に確認してから |

### 旧段階番号（11/29 の文書）との対応

- 旧段階0（GIF）→ フェーズ1。旧段階1（Windows の CPU 描画）→ フェーズ1。
- 旧段階2（キャラクター作りの画像処理）→ フェーズ3。
- 旧段階3（動きと再生）→ フェーズ1（既存の `castor-motion` / `castor-player`）とフェーズ2（データ型）。
- 旧段階4（会話・設定・接続）→ フェーズ2（保存形式・データ型）とフェーズ5（会話・インストール）。
- 旧段階5（画面をどうするか決める）→ フェーズ6の後に別途判断する。

### フェーズ2の注意（12/26 に小さな見本で確認済み）

- `plist` crate 1.x は、Swift の Float を8バイトで書く。値はビット単位で同じで、Swift でも読めたが、ファイルが約1.5倍になった。
  書き込みを Rust にする前に、4バイトで書く方法を決める。
- Swift の自動 Codable は、文字列以外をキーにした辞書を「キーと値が交互に並ぶ配列」で書く。`DeformationOp` は値を持つ enum で、
  `AvatarRig` には手書きの `init(from:)` がある。形を推測せず、実際のファイルで確かめる。
- 比べるときは、今の Swift 版で書いたファイルだけでなく、古い版で書いたファイルも読む。

移行中のバグ修正は、Swift と Rust の両方に入れ、同じ入力のテストを付ける。

## フェーズ0（2026-12-26）の結果

### やったこと

- 基準 `14d2755` の Release ツールで基準データを取得した（`scripts/rust-migration-baseline.py`、結果は下記と `docs/RUST_MIGRATION_BASELINE.md`）。
- `70e21fa..1784bfc` の差分だけを `git diff --binary ... | git apply --3way` で取り込み、7ファイル・9か所の競合を解消した。
  非競合の変更も確認し、基準側で増えた API と Rust 側の包みの統合ずれを直した:
  `AnimeFaceEstimator` の軸別スケール（`scaleXToOriginal` / `scaleYToOriginal`）、`RustDeformation` の `clothPinch` 未対応（そのリグでは nil を返して Swift へ）、
  `LayerFactory` の `mouthCavity` 必須引数、Sway の比較テストの引数順。
- `CoreModule`（26モジュール）と `CoreBackend` を `ArilsCore` に置き、`CoreModule.rustByDefault` は空にした。
  `HoleFiller.Backend`、`GIFStream.Backend`、`PetPlayer.RasterBackend` を `CoreBackend` に揃え、全部の `runsRust` 呼び出しにモジュールを渡した。
  Debug ビルドだけ `CASTOR_RUST_MODULES=motion,gif` を読む。Release は環境を読まない。
- panic 方針を B に統一した。`panic = "unwind"`、59 の本番 C 関数すべてを `castor_ffi!` マクロの `catch_unwind` で包み、panic は
  `CASTOR_INTERNAL_ERROR`（値を返す関数は 0 や null などの安全な値）に変換する。使い回すハンドル（GIF、モーション、変形、ラスタライザ、テクスチャ、レイヤー）は
  poisoned フラグを持ち、以降の呼び出しは即エラー、`*_destroy` だけは必ず解放できる。テスト専用の panic 関数 7 個は `#[cfg(test)]` にだけ置いた。
  Rust テストは 25 件（既存17 + 新規8）。
- Rust を `1.100.1` に固定した（`CastorCoreRS/rust-toolchain.toml` と CI）。`Cargo.lock` のパッケージを許可リストで検査するようにした。
  ABI の版番号 `castor_core_abi_version()` とヘッダーの `CASTOR_CORE_ABI_VERSION` を照合する Swift テストを足した。
- Swift 側のフォールバック: ラスタ・モーション・変形・GIF はエラー（panic はエラーとして返る）で Swift 版へ切り替えて続ける。
  モーションとラスタは切り替えをログに残す。GIF はストリームの途中で切り替えられないので、`PetGIFClip.make` が同じクリップを Swift 版で作り直す。
- CI を macOS / Windows × `CASTOR_RUST_CORE=0` / `=1` の4通りにし、アクションをコミット ID に固定した。
  Windows には Swift だけのテストジョブも足した。
- 比較テストを全部 `CASTOR_RUST_CORE=1` で動かした。一致しないモジュールは直さず、`withKnownIssue` に理由を付けて残した（直るとテストが失敗して気づく）。
- 基準データの計測で、Swift フォールバックの GIF writer が `enum` の中に入ったことでフレームごとに `Data` のコピー（COW）が起き、
  00040 の GIF でメモリが約30MB増えていたのを見つけた。writer をクラスで包んで元の in-place 追記に戻した（一致テストは通ったままなので、比較テストだけでは見えなかった）。

### モジュールの一致表（フェーズ0の表をフェーズ1の指示書の4条件で見直した）

「一致」と書いてよいのは、次の4つを**全部**満たしたときだけ。1つでも欠けたら「範囲不足」と書く。

1. 比較テストの見本に、指示書3章の「見本に入れるもの」（目・頭の向き・つかむ・部品の種類・描き方・おかしな入力・時間）が全部入っている
2. 実際の絵10枚で、その部品だけを Rust にした出力が、全部オフと同じ
3. 動く場面（GIF・つまむ・なでる）でも同じ
4. **Rust が本当に動いた記録がある**（黙って Swift に戻っていない）

| モジュール | 状態 | 比較テスト | 内容 |
|---|---|---|---|
| `spring` | 範囲不足 | `ArilsCoreTests/RustSpringParityTests` | ビット一致の比較テストはあるが、10枚・動く場面・動作記録はフェーズ1で確認する |
| `sway` | 範囲不足 | `ArilsMotionTests/RustSwayParityTests` | ビット一致の比較テストはある（tilt と重力は Swift 側で drive に載せる）。10枚・動く場面・動作記録はフェーズ1で確認する |
| `motion` | 不一致 | `ArilsMotionTests/RustMotionParityTests`（3件、known issue 7） | Rust は 70e21fa のまま: `TugLayer`、`BlinkFade`、新しい揺れの重力、層の順序が無い。比較入力にも `tug` が無い |
| `lipSyncAnalyzer` | 一致（フェーズ3で解消） | `ArilsMotionTests/RustLipSyncParityTests` | 1024点FFTへ変更し、Accelerate との差は `open` 2.1e-7・`form` 3.0e-7。12秒の声 5.4ms 以下、1フレーム 0.012ms 以下、既定オン |
| `lipSyncTimeline` | 一致（フェーズ3で解消） | `ArilsMotionTests/RustLipSyncParityTests` | 同 FFT と非有限標本の0化。Accelerate との差・速度は上と同じ。既定オン |
| `deformation` | 不一致（範囲不足） | `ArilsRigTests/RustDeformationParityTests` | 既存の op の比較テストはビット一致だが、`clothPinch` を持つリグでは Swift に戻る。10枚・動く場面・動作記録も未確認 |
| `raster` | 不一致 | `PetRuntimeTests/RustRasterParityTests` | オンにすると3つ変わる: ①閉じかけた目が薄くならない（10枚中10枚で違う）②つかむ操作が反応しない ③つまんだ絵の細かい網と陰影が出ない。Mac アプリでは使わない（Windows の `CastorPet` と開発用ツールだけ） |
| `gif` | 範囲不足 | `PetRuntimeTests/GIFClipTests` | GIF バイト一致の比較テストはあるが、10枚・動く場面・動作記録はフェーズ1で確認する。Mac アプリでは使わない（Mac の GIF は ImageIO。使うのは Windows の `CastorPet` と開発用ツールだけ） |
| `subjectMask` | 範囲不足 | `ArilsRigTests/RustSubjectMaskParityTests` | 比較テストは一致。4条件（10枚・動く場面・動作記録）は未確認（フェーズ3） |
| `maskRefinement` | 範囲不足 | `ArilsRigTests/RustMaskRefinementParityTests` | 同上（フェーズ3） |
| `maskFusion` | 範囲不足 | `ArilsRigTests/RustMaskFusionParityTests` | 同上（フェーズ3） |
| `subjectCandidates` | 範囲不足 | `ArilsRigTests/RustMaskFusionParityTests` | 同上（フェーズ3） |
| `downscale` | 範囲不足 | `ArilsRigTests/RustFaceReviewParityTests` | 同上（フェーズ3） |
| `holeFiller` | 範囲不足 | `ArilsRigTests/RustHoleFillerParityTests` | 比較テストは一致（5ケース）。4条件は未確認（フェーズ3） |
| `layers` | 一致（フェーズ3で解消） | `ArilsRigTests/RustLayerExtractionParityTests` | フェーズ3で `mouthCavity`・瞳孔分割・hidden eye・11層へ更新し、known issue 6件を解消。RigCompare 10,000シード、10枚/89出力/`rig_real` で一致、fallback 0 |
| `mouthKeyforms` | 不一致 | `ArilsRigTests/RustPlanBindingParityTests.rustAndSwiftMouthKeyformsMatch`（known issue 6） | Rust は古い5ポーズの口。基準側は描かれた口を静止時に保つ形＋口内レイヤー |
| `partPlan` | 不一致 | `ArilsRigTests/RustPlanBindingParityTests.rustAndSwiftPlanningMatches`（known issue 6） | 基準側で増えた頭頂への切り出し延長、口ボックスの縮小、hidden eye の引き継ぎが Rust に無い |
| `silhouetteDepth` | 範囲不足 | `ArilsRigTests/RustDepthParityTests` | 比較テストは一致。4条件は未確認（フェーズ3） |
| `ribbonDepth` | 範囲不足 | `ArilsRigTests/RustDepthParityTests` | 比較テストは一致（診断値も）。4条件は未確認（フェーズ3） |
| `bindingDepth` | 範囲不足 | `ArilsRigTests/RustPlanBindingParityTests.rustAndSwiftDepthRigBindingsMatch` | 比較テストは一致。4条件は未確認（フェーズ3） |
| `integrity` | 範囲不足 | `ArilsRigTests/RustIntegrityParityTests` | 通常の有限頂点の比較テストは一致。非有限頂点の防御は比較テストの外。4条件は未確認（フェーズ3） |
| `poseSweep` | 範囲不足 | `ArilsRigTests/RustIntegrityParityTests` | 比較テストは一致。4条件は未確認（フェーズ3） |
| `faceEstimate` | 範囲不足 | `ArilsRigTests/RustFaceEstimatorParityTests` | 比較テストは一致（軸別スケールを Swift 側で修正済み）。4条件は未確認（フェーズ3） |
| `landmarkLayout` | 不一致 | `ArilsRigTests/RustFaceReviewParityTests.rustAndSwiftLandmarkLayoutsMatch`（known issue 2） | 基準側の hidden eye 判定（`hiddenEyeScore` / `visibleEyeScore`）と、隠れた目の点を confidence から除く処理が Rust に無い |
| `faceReview` | 範囲不足 | `ArilsRigTests/RustFaceReviewParityTests` | 比較テストは一致。4条件は未確認（フェーズ3） |
| `pairColor` | 範囲不足 | `ArilsRigTests/RustFaceReviewParityTests` | 比較テストは一致。4条件は未確認（フェーズ3） |

フェーズ0で残した `withKnownIssue` は 7 テスト・27 件（motion 3件で7、layers 1件で6、mouthKeyforms 1件で6、partPlan 1件で6、landmarkLayout 1件で2）。
この時点ではどれも直していない。フェーズ1の終了時の表は、この文書のフェーズ1の節に更新する。

### 合格条件の結果

| 合格条件 | 結果 |
|---|---|
| 1. テスト（`=0` と `=1` の両方で基準以上） | 下表。すべて成功 |
| 2. 基準データが `14d2755` / `=0` / `=1`（全部オフ）で同じ | 51 出力すべてで SHA-256 が一致（各出力を5回作ったすべてが同じ）。詳細は `docs/RUST_MIGRATION_BASELINE.md` |
| 3. Mac アプリの Rust 入り Release ビルド（arm64） | `xcodebuild ... -configuration Release ARCHS=arm64 CODE_SIGNING_ALLOWED=NO build` 成功。実行ファイルに `_castor_*` が 70 個リンクされた（静的ライブラリを `Arils/Sources/CCastorCore/lib/` に置いてビルド） |
| 4. 時間・ピークメモリ・アプリの大きさとビルド時間 | 51 出力すべて SHA-256 一致（各5回とも同じ）。ピークメモリの中央値比は `=0` 1.000 / `=1` 1.002（出力ごと −14〜+10%）。時間は逐次計測中に他の CPU ジョブが動いていたため、同じ時間帯に交互に3回ずつ測った10出力で中央値比 `=0` 1.00 / `=1` 0.86、最大 +23%（GIF の実行ばらつき 20〜30% の範囲）。アプリの大きさとビルド時間は下の表（+2.08MB / +12.1%、ビルド時間 +1.1〜6.2秒）。詳細は `docs/RUST_MIGRATION_BASELINE.md` |
| 5. panic のテストと「全部オフ」のテスト | `castor-ffi/src/tests.rs`（panic の捕捉、ハンドルの poisoned、`destroy` で解放、出力不変、ABI）25件。`CoreBackendTests.linkedCoreAloneRunsNoRust` が `rustByDefault` の空と全モジュールで `.automatic` が Rust を走らせないことを確認 |
| 6. 作業場所に未コミットの変更が残っていない | この文書と基準表をコミットしたあと、作業ツリーに変更が無いことを確認済み |

テスト件数（実際に動かした数）:

| 対象 | `=0`（Swift だけ） | `=1`（Rust をリンク、全モジュール自動オフ） | `14d2755` の件数 |
|---|---|---|---|
| Arils（`swift test --package-path Arils`） | 352 passed | 376 passed（27 known issues） | 349 |
| CastorCore（`swift test --package-path CastorCore`） | 168 passed | 168 passed（Rust に依存しない） | 168 |
| CastorDesktop（`swift test --package-path CastorDesktop`） | 111 passed | 113 passed | 111 |
| Mac アプリ（`xcodebuild test ... -only-testing:CastorTests`） | 45 passed（ライブラリ無し） | 45 passed（ライブラリ有り） | 45 |
| Python（`scripts/tests/test_*.py`） | 71 passed（5 skipped、4スクリプト合計） | 同左 | 56（5 skipped） |
| Rust（`cargo test` in `CastorCoreRS`） | 25 passed | 25 passed | 17 |

Mac アプリの大きさとビルド時間（Release、arm64、同じソース、`DerivedData` は毎回新規、Rust の静的ライブラリはビルド済み）:

| | Swift だけ | Rust 入り | 増え方 |
|---|---|---|---|
| `Castor.app/Contents/MacOS/Castor` | 17,151,144 bytes | 19,231,432 bytes | +2,080,288 bytes（+12.1%） |
| xcodebuild のビルド時間（2回） | 42.7 秒 / 75.7 秒 | 43.8 秒 / 81.9 秒 | +1.1 秒（+2.5%）/ +6.2 秒（+8.2%）。同時刻の他ジョブで変動 |
| リンクした `_castor_*` シンボル | 0（Rust 分） | 70 | — |

### 基準データと速さ

`docs/RUST_MIGRATION_BASELINE.md` に、51出力の SHA-256、5回の中央値（時間・ピーク RSS）、同時刻の交互計測を置いた。要点:

- **SHA-256**: `14d2755` / `=0` / `=1` の51出力すべて一致。各出力を5回作ったすべてが同じだった。
- **時間**: 逐次計測の間、この Mac で別の Python ジョブが CPU を使っていたため、全体の時間は環境の影響を受けた。同じ時間帯に
  `14d2755` / `=0` / `=1` を交互に3回ずつ（`motion` と `00003` / `00019` / `00040` の `rig`・`pose-20-10`・`gif` の10出力）測ると、
  中央値の比は `=0` 1.00、`=1` 0.86、最大は `00003/gif` の +23%（GIF は同じビルドの5回でも 20〜30% 揺れる）。
- **ピークメモリ**: 51出力の中央値の比は `=0` 1.000、`=1` 1.002（出力ごとの範囲 −14〜+10%）。逐次計測・交互計測のどちらでもほぼ同じ。
- **見つけて直した退行**: 基準データの計測で、Swift フォールバックの GIF writer が `enum` の値として持たれたことでフレームごとに
  `Data` のコピーが起き、`00040/gif` のメモリが約30MB増えていた。writer をクラスで包んで直し、上の数字は修正後のもの。
- アプリの大きさとビルド時間は「合格条件の結果」の表（Release、arm64、Rust 入りで実行ファイル +2.08MB / +12.1%、ビルド時間は +1.1〜6.2 秒で、他の CPU ジョブの影響を含む）。


### この指示書と違うやり方をした所

- `mouthKeyforms` の Rust 分岐は消さず、`backend.runsRust(.mouthKeyforms)` として残した。`rustByDefault` は空なので既定では一度も走らない。
  消すと `.rust` 指定の比較テストが「一致」に見えてしまうため、古い形のまま残して `withKnownIssue` で不一致を見えるようにした。
- `castor_motion_controller_applied_behavior` は状態コードではなく振る舞いの番号（0〜4）を返すので、この関数だけ macro に `fallback 0 => i32` を足した。
  汎用の `i32` 用フォールバック 3 は「speaking」と読めてしまうため。
- GIF のフォールバックはストリーム途中で切り替えず、`PetGIFClip.make` が同じクリップを Swift 版で最初から作り直す（途中までのフレームを Swift の writer に移せないため）。
- `RustPlanBindingParityTests` を「計画」「口の形」「深度リグ」の3テストに分け、known issue の範囲をモジュールごとにした（テストの削除・緩和ではない）。
- ツールチェーンの固定ファイルは置いたが、手元には `1.100.1` という名前の toolchain がまだ無い（`stable` が 1.100.1）。ダウンロードせずに済ませるため、
  ローカルの検証は `RUSTUP_TOOLCHAIN=stable` を付けて実行した。`rust-toolchain.toml` をそのまま使うと初回に 1.100.1 のダウンロードが走るので、本人の確認待ち。
- Xcode はパッケージのマニフェスト評価を内容のハッシュでキャッシュし、`FileManager.fileExists` の結果を再利用する。同じ `Arils/Package.swift` で
  Rust なしの Xcode ビルドを先にしていると、後から静的ライブラリを置いてもリンクされなかった。`Arils/Package.swift` のコメントを変えると再評価されてリンクされた。
  CI の新規チェックアウトでは起きないが、手元で切り替えるときは注意が要る。

### 確認していないこと

- Windows の実機（表示・作成・GIF・インストーラ）と、今回の Windows CI。push していないので CI は未実行。Windows での `panic = "unwind"` のリンクとテストも未実行。
- アプリの画面での動作確認（起動しての目視）。ビルドと単体テストだけ。
- `Castor/scripts/build-castor-app.py` のフルパッケージ（Setup・モデル同梱）は回していない。Mac アプリは `xcodebuild` の Release ビルドで確認した。
- Intel Mac（x86_64）向けのビルドと、生成したアプリの起動。
- 手元での `rust-toolchain.toml` による自動ツールチェーン選択（前述）。


## フェーズ1（2026-12-27）の結果

### やったこと

- 切り替えと比較の道具を追加した。`CoreBackend.runsRust` の `.automatic` は `CoreModule.rustByDefault` のモジュールだけ Rust にし、
  Debug と `-DCASTOR_RUST_COMPARE` の Release では `CASTOR_RUST_MODULES` があれば既定を置き換える（空文字は全部オフ）。
  通常の Release とアプリは環境を読まず、`RustCoreActivity` の数え上げとフォールバック計測はコンパイルされない。
  開発ツール（`pet-rig`、`pet-snapshot`、`arils-motion-eval`）は終了時に `rust-core: <module> rust=<n> fallback=<m>` を標準エラーへ出す。
  失敗させて Swift へ切り替わるテストは Debug のインスタンス単位フックで行う（共有の静的状態を使わない）。
  `scripts/rust-module-compare.py` は10枚・6種類の静止画モード・GIF 2種・つまむ66コマ・なでる90コマ・モーションの
  79出力を全オフと1モジュールずつ比べ、動作記録と fallback=0 を検査する。`scripts/build-castor-app.py` は strip 前に
  Rust のシンボル（`_castor_core_abi_version` など）が実行ファイルに入っていることを確かめる。
- `castor-raster` を Swift `14d2755` に合わせた。閉じかけの目の `BlinkFade`、つまんだときの細かい網の UV・三角形・
  頂点ごとの明るさ（opacity 適用後に RGB へ掛けて alpha に clamp）、`PetPlayer.contact` 用の `castor_raster_texture_alpha` を足した。
  `CastorRasterPart` に `light` / `light_count` が増えたため ABI を 2 に上げた。テクスチャを RGBA8 から Rust 内で前乗算して作る
  `castor_raster_texture_create_rgba8` と、factor=1 のときに余分な複製を作らない処理を足し、Swift だけの実行に対する
  ピークメモリの差を抑えた。
- `castor-motion` を `14d2755` に合わせた。層の順序、呼吸・居眠り・姿勢・瞬き・視線・顔追従・ペット・くしゃみ・
  マイクロアクションの更新、揺れの重力・順序・NaN/無限の扱い、`TugLayer` を移植した。つまむ入力のパラメータ表に
  未登録の ID を `castor_motion_controller_add_parameter` で足せるようにし、motion の known issue 3件（7件）は解消した。
- `castor-player` の変形を `14d2755` に合わせた。ブレンド形式を version 2 に上げて op タグ7 `clothPinch` を読み、
  全キーフォームの後に clothPinch を足す順序、子へ継承しないこと、短い freedom の扱いを入れた。v1 のブレンドは拒否する。
  Apple の最適化 Swift は同じ角度の sin/cos を `__sincosf_stret` にまとめるが Debug Swift は別々に呼ぶため、
  Release の静的ライブラリから `castor_core_set_swift_debug_math(1)` で切り替えられるようにした（通常 Release は 0 のまま）。
- サイズの上限と `try_reserve` を FFI 境界に入れた（下の表）。GIF は寸法を u16 に収め、量子化・LZW・フレーム予約を
  失敗可能にした。変形のブレンドは 256MiB・総頂点 1,048,576・件数 4,194,304 まで、モーションはパラメータ 4096・
  揺れ 256・名前表 1MiB・口パク標本 2^26・フレーム 2^24 までにした。上限超過は `CASTOR_INVALID_ARGUMENT`、
  割り当て失敗は `CASTOR_INTERNAL_ERROR` を返し、出力を書かずハンドルを壊さない。
- `THIRD_PARTY_NOTICES.md` に Rust 標準ライブラリの Apache-2.0 OR MIT と例外・同梱ライセンス一覧を追加し、
  静的検査にアクションのコミット固定、`#[export_name]` / `extern "C"` の検出、`CASTOR_RUST_COMPARE` が
  配布ビルドに入らないこと、開発ツールの動作記録、strip 前の Rust シンボル検査を追加した。
- `gif` → `spring` → `sway` → `deformation` → `raster` → `motion` の順に1つずつ `rustByDefault` へ入れ、
  各コミットで通常 Release の既定ビルドと全オフの基準ビルドを79出力で比べてすべて同じことを確認した。
  テストの `CoreModule.rustByDefault == [...]` も同じ承認済みリストに固定した。

### モジュールの一致表（フェーズ1終了時点）

「一致」は4条件（見本の網羅、10枚の単独比較、動く場面、Rust が動いた記録）を全部満たしたものだけ。
動作記録の数は `scripts/rust-module-compare.py` の1モジュール実行で出た `rust` 回数と `fallback` 回数（79出力合計）。

| モジュール | 状態 | 比較テスト | 見本 | 10枚単独 | 動く場面 | 動作記録（rust / fallback） |
|---|---|---|---|---|---|---|
| `gif` | 一致 | `PetRuntimeTests/GIFClipTests` | 比較テスト + 6モード | 79出力一致 | GIF 2種・なでる等 79出力一致 | `486 / 0` |
| `spring` | 一致 | `ArilsCoreTests/RustSpringParityTests` | 比較テスト + 6モード | 79出力一致 | GIF・つまむ・なでる・モーション 79出力一致 | `28,523,186 / 0` |
| `sway` | 一致 | `ArilsMotionTests/RustSwayParityTests` | 比較テスト + 6モード | 79出力一致 | GIF・つまむ・なでる・モーション 79出力一致 | `1,503,192 / 0` |
| `deformation` | 一致 | `ArilsRigTests/RustDeformationParityTests`（clothPinch 含む） | 比較テスト + 6モード | 79出力一致 | GIF・つまむ・なでる・モーション 79出力一致 | `957 / 0` |
| `raster` | 一致 | `PetRuntimeTests/RustRasterParityTests`, `RustRasterCoverageTests` | 比較テスト + 6モード | 79出力一致 | GIF・つまむ・なでる・モーション 79出力一致 | `1,148 / 0` |
| `motion` | 一致 | `ArilsMotionTests/RustMotionParityTests`（TugLayer 含む） | 比較テスト + 6モード | 79出力一致 | GIF・つまむ・なでる・モーション 79出力一致 | `751,596 / 0` |
| `surfaceGrip` | 一致（B→既定オン） | `ArilsRigTests/RustSurfaceParityTests` | 全 response・BlinkFade 201点・NaN | 79出力一致 | つまむ・なでるを含む79出力一致 | `1 / 0` |
| `surfacePatch` | 一致（B→既定オン） | `ArilsRigTests/RustSurfaceParityTests` | PartParallax 風リグ・deform/unproject | 79出力一致（実画像の activity は init 検証） | つまむ・なでるを含む79出力一致 | `38 / 0` |
| `surfaceMotion` | 一致（B→既定オン） | `ArilsRigTests/RustSurfaceParityTests` | pull/release/stop・odd timing | 79出力一致 | つまむ・なでるを含む79出力一致 | `1,200 / 0` |
| `archiveRead` | 一致 | `ArilsRigTests/RustArchiveReadParityTests`, `RustArchiveReadActivityTests` | 16フィクスチャ + 旧形式 + 変異 | 79出力一致 | 79出力一致（.arils 読込） | `68 / 0` |
| `savedPetRead` | 一致 | `PetRuntimeTests/RustSavedPetReadTests`, `Castor/RustSavedPetReadTests` | 2 JSON + 43 odd + 変異 | 専用テスト（79/51はJSON経路なし） | 専用テスト（JSON 読込） | 読込テストで 1 / 0 |
| `lipSyncAnalyzer` | 一致（フェーズ3） | `ArilsMotionTests/RustLipSyncParityTests` | LipCheck 5レート + 非有限入力テスト | 0回（実画像・89出力の経路外） | 0回（評価ツール用） | Debug の専用テストで成功1回・fallback 0。Accelerate 差 `open` 2.1e-7 / `form` 3.0e-7、12秒 5.4ms 以下・1フレーム 0.012ms 以下 |
| `lipSyncTimeline` | 一致（フェーズ3） | `ArilsMotionTests/RustLipSyncParityTests` | 同上 | 0回（実画像・89出力の経路外） | 0回（評価ツール用） | 同上。非有限入力でも Swift と同じ NaN の出方 |
| `subjectMask` | 一致 | `ArilsRigTests/RustSubjectMaskParityTests` | RigCompare 10,000 + 20回テスト | 0回（10枚の作成はモデル経路） | 89出力で15回・same | 89出力 15 / 0、`rig_real` 0 / 0 |
| `maskRefinement` | 一致 | `ArilsRigTests/RustMaskRefinementParityTests` | RigCompare 10,000 + 20回テスト | 0回（経路外） | 0回（経路外） | 実画像経路は0回。RigCompare・パリティで一致、fallback 0 |
| `maskFusion` | 一致 | `ArilsRigTests/RustMaskFusionParityTests` | RigCompare 10,000 + 20回テスト | 0回（モデル無しの89出力） | `rig_real` で10回 | `rig_real` 10 / 0（89出力は0回） |
| `subjectCandidates` | 一致 | `ArilsRigTests/RustMaskFusionParityTests` | RigCompare 10,000 + 20回テスト | 0回（`rig_real`） | 89出力で15回・same | 89出力 15 / 0、`rig_real` 0 / 0 |
| `downscale` | 一致 | `ArilsRigTests/RustFaceReviewParityTests` | RigCompare 10,000 + 20回テスト | 10枚の `.rig` 一致（`rig_real` 84回） | 89出力 same | 89出力 40 / 0、`rig_real` 84 / 0 |
| `holeFiller` | 一致 | `ArilsRigTests/RustHoleFillerParityTests` | RigCompare 10,000 + 20回テスト | A時点で10枚の `.rig` 一致 | A時点 89出力 same | A時点 89出力 50 / 0・`rig_real` 134 / 0（C後の最終実行では0回） |
| `layers` | 一致 | `ArilsRigTests/RustLayerExtractionParityTests` | RigCompare 10,000 + 20回テスト | 10枚の `.rig` 一致 | 89出力 same | 89出力 15 / 0、`rig_real` 42 / 0 |
| `mouthKeyforms` | 一致 | `ArilsRigTests/RustPlanBindingParityTests` | RigCompare 10,000 + 20回テスト | 10枚の `.rig` 一致 | 89出力 same | 89出力 45 / 0、`rig_real` 126 / 0 |
| `partPlan` | 一致 | `ArilsRigTests/RustPlanBindingParityTests` | RigCompare 10,000 + 20回テスト | 10枚の `.rig` 一致 | 89出力 same | 89出力 15 / 0、`rig_real` 42 / 0 |
| `silhouetteDepth` | 一致 | `ArilsRigTests/RustDepthParityTests` | RigCompare 10,000 + 20回テスト | 0回（経路外） | 0回（経路外） | 実画像経路は0回。RigCompare・パリティで一致、fallback 0 |
| `ribbonDepth` | 一致 | `ArilsRigTests/RustDepthParityTests` | RigCompare 10,000 + 20回テスト | 0回（経路外） | 0回（経路外） | 実画像経路は0回。RigCompare・パリティで一致、fallback 0 |
| `bindingDepth` | 一致 | `ArilsRigTests/RustPlanBindingParityTests` | RigCompare 10,000 + 20回テスト | 0回（経路外） | 0回（経路外） | 実画像経路は0回。RigCompare・パリティで一致、fallback 0 |
| `integrity` | 一致 | `ArilsRigTests/RustIntegrityParityTests` | RigCompare 10,000 + 20回テスト | A時点で10枚の `.rig` 一致 | 最終89出力・`rig_real` では単独0回（`poseSweep` 内） | A時点 89出力 375 / 0・`rig_real` 1050 / 0。C以降は `poseSweep` に集約（単独カウンタ0） |
| `poseSweep` | 一致 | `ArilsRigTests/RustIntegrityParityTests` | RigCompare 10,000（980件）+ 20回テスト | 89出力で15回 | `rig_real` 42回 | 89出力 15 / 0、`rig_real` 42 / 0。`integrity` を内包 |
| `faceEstimate` | 一致 | `ArilsRigTests/RustFaceEstimatorParityTests` | RigCompare 10,000 + 20回テスト | 10枚の `.rig` 一致（`rig_real` 84回） | 89出力 same | 89出力 14 / 0、`rig_real` 84 / 0 |
| `landmarkLayout` | 一致 | `ArilsRigTests/RustFaceReviewParityTests` | RigCompare 10,000 + 20回テスト | 0回（89出力・`rig_real` の作成経路） | `rig_real` で80回 | `rig_real` 80 / 0（89出力は0回） |
| `faceReview` | 一致 | `ArilsRigTests/RustFaceReviewParityTests` | RigCompare 10,000 + 20回テスト | 10枚の `.rig` 一致（`rig_real` 186回） | 89出力 same | 89出力 15 / 0、`rig_real` 186 / 0 |
| `pairColor` | 一致 | `ArilsRigTests/RustFaceReviewParityTests` | RigCompare 10,000 + 20回テスト | 0回（経路外） | 0回（経路外） | 実画像経路は0回。RigCompare・パリティで一致、fallback 0 |
| `matteCleanup` | 一致 | `RustPhase3CParityTests` / `RigPortableFallbackTests` | RigCompare 10,000 + 20回テスト | 89出力で10回 | 背景付き・89出力 same | 89出力 10 / 0、`rig_real` 20 / 0（背景付き10枚） |
| `mascotFace` | 一致 | `RustPhase3CParityTests` | RigCompare 10,000 + 20回テスト | 89出力で15回 | 89出力 same | 89出力 15 / 0、`rig_real` 84 / 0 |
| `followingHair` | 一致 | `RustPhase3CParityTests` | RigCompare 10,000 | 0回（新規作成では未使用） | 保存再読込テストで一致 | 89出力・`rig_real` とも0回。専用テスト・RigCompare で一致、fallback 0 |

フェーズ3終了時点で `withKnownIssue` は0件（B で20件をすべて解消）。`lipSyncAnalyzer` / `lipSyncTimeline` も FFT 化して既定オンにした（全34モジュール）。

### 比較と基準データの結果

- `scripts/rust-module-compare.py` の79出力は、全オフの基準に対して6モジュールとも `same`。各モジュールの `fallback` は0で、
  上の表のとおり `rust` が記録された。RGBA8 テクスチャ化の変更後にも6モジュールを再実行して同じ結果だった。
- 通常 Release の既定ビルド（6モジュール全部オン）と `-DCASTOR_RUST_COMPARE` の全オフ基準（`CASTOR_RUST_MODULES=`）を
  79出力で比べた結果も、各モジュールを有効にした6コミットと最終変更のすべてで `same` だった。
- `scripts/rust-migration-baseline.py --repeat 1` の51出力（10枚の `rig`、4モードの静止画、`gif`、`motion`）は
  すべて安定し、保存済みの `14d2755` / `=0` / `=1`（全オフ）の SHA-256 と0件の不一致だった。

### 性能とメモリ

通常 Release の `=1`（既定の6モジュールを有効）と `=0`（Swift だけ）を、同じ時間帯に交互の順番で3回ずつ測った
（10出力、`/usr/bin/time -l`、出力 SHA-256 は毎回 `14d2755` の基準と一致）。1回の表は中央値。

| 出力 | `=0` ms | `=1` ms | 時間 `=1/=0` | `=0` RSS kB | `=1` RSS kB | RSS `=1/=0` |
|---|---:|---:|---:|---:|---:|---:|
| `motion` | 4355.1 | 800.6 | 0.18 | 68,272 | 68,592 | 1.00 |
| `00003/rig` | 180.3 | 178.2 | 0.99 | 115,616 | 115,920 | 1.00 |
| `00003/pose-20-10` | 19.2 | 19.5 | 1.01 | 33,568 | 36,720 | 1.09 |
| `00003/gif` | 9445.9 | 3690.2 | 0.39 | 96,336 | 92,816 | 0.96 |
| `00019/rig` | 218.7 | 214.2 | 0.98 | 135,632 | 136,016 | 1.00 |
| `00019/pose-20-10` | 21.3 | 20.6 | 0.97 | 45,648 | 47,504 | 1.04 |
| `00019/gif` | 12989.2 | 4662.3 | 0.36 | 109,808 | 103,968 | 0.95 |
| `00040/rig` | 113.4 | 112.6 | 0.99 | 70,000 | 70,352 | 1.01 |
| `00040/pose-20-10` | 17.4 | 17.6 | 1.01 | 26,640 | 26,736 | 1.00 |
| `00040/gif` | 3452.3 | 1516.5 | 0.44 | 80,128 | 77,920 | 0.97 |

中央値の比は時間 `=1/=0` 0.973（最大 1.01、最小 0.18）、RSS 1.003（最大 1.09、最小 0.95）。
この交互計測は A の6モジュールをオンにした `d13e24e` 時点の値。その後の Release sincos・raster エラー分岐の修正と
B（既定オフ）は、既定の計算経路の量を変えない。
計測前後の uptime は `11:39 up 6 days, 14:16, load averages: 4.82 6.32 5.61` →
`11:41 up 6 days, 14:18, load averages: 3.28 5.26 5.29` で、同時刻に他の Python プロセスが CPU を使っていた。
交互に順番を変えて測っている。Rust のモーション評価はこのハーネスで約5倍速く、GIF は約2.3〜2.8倍速い。
描画中心の実際のアプリ全体では、時間はほぼ描画で決まるため同じ桁の短縮にはならない。

コピー回数: 専用の自動カウンタはない。フェーズ1で増やした主なコピーは1フレーム1回の C ABI 出力バッファで、
テクスチャは RGBA8 を Rust へ渡して直接前乗算し、Swift の float 配列と factor=1 の複製を除いた
（この変更前のスナップショットのピーク RSS は Swift だけより約13MB高かったが、変更後は上の表の差に収まった）。
GIF writer をクラスで包んだフェーズ0の修正はそのまま。

### サイズ上限

| 対象 | 上限 | 上限超過 | 割り当て失敗 |
|---|---|---|---|
| GIF | 寸法 1〜65535、FFI のフレーム長は `width*height*4` に一致 | `CASTOR_GIF_INVALID_ARGUMENT` / `INVALID_STATE` | `CASTOR_GIF_INTERNAL_ERROR` |
| raster | 寸法 1〜65535、画素数 `2^28`、部品数 65,536、`light` は頂点数と一致 | `CASTOR_INVALID_ARGUMENT` | `CASTOR_INTERNAL_ERROR` |
| deformation | ブレンド 256MiB、総頂点 1,048,576、件数 `2^22`、version 2 のみ | `CASTOR_INVALID_ARGUMENT` | `CASTOR_INTERNAL_ERROR` |
| motion | パラメータ 4096、揺れ 256、名前表 1MiB、口パク標本 `2^26`、フレーム `2^24` | `CASTOR_INVALID_ARGUMENT` | `CASTOR_INTERNAL_ERROR` |
| rig（フェーズ3準備） | 画像・マスク・深度の1辺 65,535、全体 `2^28` 画素、部品 65,536、点・頂点 1,048,576、インデックス・候補 4,194,304、厚み行 65,535、`fill_hole` 作業格子の1辺 65,535。入力の RGBA8 と float 平面は `bitmap()` / `plane()` が長さを照合（`plane()` も長さを受け取る） | `CASTOR_INVALID_ARGUMENT` | `CASTOR_INTERNAL_ERROR` |
| infer（フェーズ4） | 画像・マスクは1辺 65,535、全体 `2^28` 画素。モデルの入力・出力は1つ `2^28` 値まで。部品 1024、検出候補 `2^20`、refiner タイル `2^18`。`PartModelDescription` は Swift の `validate()` と同じ範囲（format 1、canvas 256〜4096 / multiple 1〜256、student 16〜2048、tile 16〜1024 / overlap 1 以上かつ `2*overlap < tile`、factor 1 以上の有限、cull 有限、モデル名、body に `head`、重複なし、drawOrder）。A-1 の `segmentation`: letterbox は `0 <= top/left` かつ `top+height <= 1024`・`left+width <= 1024`、幅・高さ 1 以上。入力は `3*1024*1024` 値、letterboxed RGBA8 は `box.width*box.height*4` バイト、答えは `1024*1024` 値で全部有限（NaN・無限大は `CASTOR_INVALID_ARGUMENT` で出力を書かない）。A-2 の `faceDetect`: 元画像は幅・高さ 1 以上で画像上限内、RGB8 は `width*height*3` バイト、keep-ratio resize 後と 32 倍数 pad 後が 1 以上・画像上限内・入力 `3*padH*padW` 値（極端な縦横比で短辺が 0 に丸まる入力は拒否）。答えは shape を厳密に確認: p2..p5 は `[1,256,ceil(pad/stride)]`、rpn_score0..4 は `[1,3,...]`、rpn_delta0..4 は `[1,12,...]`（stride 4/8/16/32/64）、各レベル候補 `2^20` 以下・提案はレベルごと 1000 以下・RoI 1000 以下、box head は `[N,2]` と `[N,4]`（N は RoI 数）、landmark 入力は `[1,3,256,256]`、heatmaps は `[1,28,64,64]`。答えの値は全部有限（NaN・無限大は `CASTOR_INVALID_ARGUMENT` で出力を書かず、panic や範囲外読み取りもしない）。RoIAlign の格子・タップと出力は checked 演算と `try_reserve`、結果は 89 値（box 4・score 1・keypoints 28×3）。顔なしは成功の別 status（`CASTOR_INFER_FACE_NONE=4`）で出力を書かず box head / landmarks を動かさない。ハンドルは正しい順序の呼び出しだけを受け付け、パニック後は destroy のみ。B-1 の `partDecompose`: 入力 RGBA8 は幅・高さ 1 以上・画像上限内で `width*height*4` バイト。説明は `PartModelDescription.validate` と同じ範囲に加え、タグと drawOrder は合計 1024 以下、drawOrder はタグと同じ上限、モデル入力・出力は `2^28` 値以下。canvas は `4*幅*高さ` が `2^28` 値以下、letterbox と head crop の各段も画像上限内。答えは body `4*bodyTags*bodyH*bodyW` 値、head `4*headTags*headH*headW` 値、refiner は 1 枚 `4*tile*tile` 値で要求したバッチ数以下の枚数（すべて有限、NaN・無限大は `CASTOR_INVALID_ARGUMENT`、検証してから状態を変える）。refiner の要求は 1 バッチ `refiner_batch` 枚（0 は 1、`2^18` 以下）、総タイル数 `2^18` 以下、1 パートの候補タイル `2^18` 以下。空画像は `CASTOR_INFER_PART_EMPTY=5`（Swift の `emptyImage`、失敗ではない）。結果は info・レイヤー `tags` 枚（`canvas_w*canvas_h*4` バイト）・canvas・必要なら深度入力の絵 `4*bodyH*bodyW` 値とアルファ `tags` 枚（`bodyH*bodyW` バイト）を copy/take で受け取り、Rust 側のバッファを解放する。B-2 の `partRepair`: straight は入力画像が幅・高さ 1 以上・画像上限内で `width*height*4` バイト、被写体マスクは同じ大きさのときだけ使い値は全部有限、出力も同じバイト数。repaired は入力画像・repair mask・出力がそれぞれ `width*height*4` バイト、canvas が 1 以上・画像上限内で各レイヤーが `canvas_w*canvas_h*4` バイト、レイヤー数 `1024` 以下、`padded_width`/`padded_height` は 1 以上で座標計算は checked（書き込み前に検査）。どちらも失敗時は出力を書かない。B-3 の `partDepth`: 説明は format 1、高さ・幅 16〜2048、入力タグ・深度タグは空でなく各 1024 以下・重複なし・深度タグは入力タグの部分集合、`model`/`onnx` はファイル名のみ、`input`/`output` は空でない、`fallback` は深度タグと同じ数で有限かつ 0〜1、入力テンソル `(4+inputTags)*H*W` と出力 `depthTags*H*W` はそれぞれ `2^28` 値以下。入力の絵は `4*H*W` 値で全部有限、アルファは `inputTags` 枚で各 `H*W` バイト、答えは `depthTags*H*W` 値で全部有限（NaN・無限大は `CASTOR_INVALID_ARGUMENT` で出力を書かない）。`begin` は説明・枚数・長さ・ポインタを調べ、`write_input` はモデル入力を直接書き、`finish` は答えを検証してから深度面と平均を直接書く。ハンドルは正しい順序（begin → write_input → finish）だけを受け付け、パニック後は destroy のみ。C の `partParallax`: canvas は幅・高さ 1 以上・画像上限内、タグ・drawOrder は各 1024 以下、レイヤーはタグと同数（1024 以下）で各 `width*height*4` バイト（呼び出しの間だけ借り、写さない）、mapping は `padded_width`/`padded_height`/`canvas_width`/`canvas_height` が 1 以上。深度はタグ・平均が各 1024 以下・同数・全部有限、平面付きならフレーム必須で `frame.width*height` が画像上限内、`fitted` は正で `offset+fitted <= frame`、平面はタグと同数で各 `frame.width*height` 値・全部有限。ownership の 4 矩形は全部有限。出力レイヤーは pending に1つだけ持ち、`output_info` で `has` と矩形を調べ、`take_output` が同じ長さのときだけ写して解放する。removingHair/removingPulled はテクスチャと同じサイズの出力へ直接書き、入出力長・レイヤー長・タグ名・範囲・有限性を書き込み前に検査する。点の一括呼び出し（depth / exposedLegCover）は 1 回 `2^20` 点以下（`CASTOR_INFER_MAX_PARALLAX_POINTS`）、点はインターリーブした有限の x,y、出力長は点数と一致。depth は一時配列に計算してから書き、途中の点で失敗しても呼び出し元の出力を変えない。 | `CASTOR_INVALID_ARGUMENT` / `INVALID_STATE` | `CASTOR_INTERNAL_ERROR` |

上限は呼び出し元の配列を読む前・出力を書く前に検査し、失敗しても既存ハンドルと出力ポインタは変えない。
`try_reserve` は GIF の量子化・LZW・フレーム予約、raster の作成・縮小・描画、変形のブレンド読み込みと評価、
モーションの作成・パラメータ追加、rig の入力コピー（`bitmap()` / `plane()`）・レイヤー点列・整合性の部品表と平面、
`castor-rig` 内の画像サイズの確保（`alloc_filled` / `alloc_with_capacity` / `alloc_copy`、失敗は FFI の `catch_unwind` が
`CASTOR_INTERNAL_ERROR` に変換）に使っている。`castor-infer` の画像・平面の確保も同じ `alloc_*` と `reserve_exact` を通し、
掛け算・足し算は確保の前に checked 演算で調べる。A-2 の `faceDetect` も resize 画像・RPN 候補・NMS 作業配列・RoIAlign のタップ・最終結果の確保を `reserve_exact` と checked 演算で行う。B-1 の `partDecompose` も canvas・letterbox・head crop・refiner の各平面、ジョブ・feather・累積・出力レイヤー、FFI のタグ表と refiner 回答表を `reserve_exact` / `alloc_values` と checked 演算で確保し、画像・モデル値・part・候補・タイルの上限を確保前に調べる。B-2 の `partRepair` は出力を呼び出し元の配列へ直接書き、Rust 側ではレイヤーの参照表だけを `reserve_exact` で確保する（画像・レイヤーは写さない）。B-3 の `partDepth` もモデル入力・深度面・平均を呼び出し元の配列へ直接書き、説明のタグ表と `begin`/`write_input`/`finish` のアルファ参照表だけを `reserve_exact` / `alloc_values` で確保する（絵とアルファは写さない）。C の `partParallax` は canvas の各面・隠れた色・pulled 面・露出脚面・深度格子を `alloc_filled` / `alloc_values`（`try_reserve`）で確保し、ref 表・タグ表・キャッシュは `reserve_exact`、寸法と掛け算はすべて checked。部品レイヤーと深度フレームは `begin` の呼び出しの間だけ借りて写さない（隠れた色の計算で必要な面だけ内部に作る）。C の窓口は `castor_infer_check_image` で同じ画像上限を検査する。
rig のレイヤーハンドルは不正な取得のあとも再利用でき、`*_destroy` は常に解放する。

### テスト件数（フェーズ1）

| 対象 | `=0`（Swift だけ） | `=1`（Rust をリンク、既定の6モジュールを有効） |
|---|---|---|
| Arils（`swift test --package-path Arils`） | 352 passed | 399 passed（20 known issues） |
| CastorCore（`swift test --package-path CastorCore`） | 168 passed | 168 passed |
| CastorDesktop（`swift test --package-path CastorDesktop`） | 111 passed | 119 passed |
| Mac アプリ（`xcodebuild test ... -only-testing:CastorTests`） | — | 45 passed（Rust 入り Debug） |
| Rust（`cargo test` in `CastorCoreRS`） | — | 51 passed（ffi 14、raster 7、motion 7、player 17、gif 3、rig 3） |
| Python（`scripts/tests/test_*.py` 4本） | 76 run / 71 passed / 5 skipped | 同左（core 20、distribution 40 中5 skipped、bridge 6、windows neural 10） |

Rust 入り Release の Mac アプリは `xcodebuild ... -configuration Release ARCHS=arm64 CODE_SIGNING_ALLOWED=NO build` が成功し、
`Castor.app/Contents/MacOS/Castor` は 19,496,024 bytes、`nm -gU` で `_castor_*` が88個（フェーズ0は 19,231,432 bytes・70個、
B の14関数を足す前は 19,324,024 bytes・74個）。
静的ライブラリの ABI は 2（`CASTOR_CORE_ABI_VERSION` / `castor_core_abi_version()`）で、Swift のテストが一致を確認する。

### B の前に直した2つ（2026-12-27 追記）

1. **motion の小さな目の揺れ（Release の sin/cos）**: Release の Swift は同じ角度の `cos`/`sin` を
   `__sincosf_stret` にまとめるため、`castor-motion` の視線マイクロサッケードと口パク DFT も
   `castor-player` と同じ `sincos` を使うようにした。`castor_core_set_swift_debug_math` は motion 側の
   フラグも切り替え、Debug の `RustMotion` と口パクの包みが 1 を設定する。
   確認: Release の `swift test -c release -Xswiftc -enable-testing --filter "rust|Rust"` で Arils の
   `rustAndSwiftMotionMatchWhenLeftAlone` を含む27テスト（20 known issues）が成功し、CastorDesktop も成功した。
   CI の macOS・Rust 入りジョブに同じ Release パリティテストの手順を追加した。
2. **Rust が絵を断ったときの無言の部品消え**: `RustRaster.makeTexture` の結果を「PNG を読めない（部品を飛ばす）」と
   「Rust が拒否した（`releaseTextures()` して `false` を返し Swift に戻る）」に分けた。70000×4 の体の PNG を
   入れた `rustRasterizerFallsBackWhenRustRejectsOversizedTexture` を追加し、Swift と同じ絵になること、
   Rust ラスタライザが外れてフォールバックが記録されることを確認した（Release でも成功）。読めない PNG は従来どおり
   その部品だけ飛ばす。
3. 修正後の再確認: `rust-module-compare.py` の79出力は6モジュールとも `same`・`fallback=0`、51出力は
   `14d2755`/`=0`/`=1` と SHA-256 が一致、`=0` の Arils 352・CastorDesktop 111・CastorCore 168、
   `=1` の Arils 381（20 known issues）・CastorDesktop 119・CastorCore 168 が成功した。

### フェーズ1 B（2026-12-27）: つかむ操作の計算

- `CoreModule` に `surfaceGrip`・`surfacePatch`・`surfaceMotion` を追加した。既定はすべてオフで、`rustByDefault` は承認済み6モジュールのまま。
  静的検査の `CoreModule` 一覧は29モジュールに更新した。
- `castor-player` に `BlinkFade`（単独の C 関数にはせず SurfaceGrip 内で使用）、`SurfaceGrip.hit` と中の判定すべて、
  `SurfacePatch`（init の anchor 検証・deform・unproject、内部の motion/height/shade）、
  `SurfaceInteraction`・`SurfacePose.applyPosture`、`ClothGrip.grab` を移植した。`CSUR` version 1 のリグを C ABI で渡し、
  透明度と `covers` は Swift の `@convention(c)` 関数ポインタとコンテキストで呼ぶ。パッチの可変長メッシュは Rust 所有の
  バッファで返し、専用の free 関数で解放する。C の窓口は `castor_surface.h` に14関数（ABI は 2 のまま）。
- Swift の `SurfaceGrip.hit`・`SurfacePatch.init`・`SurfaceInteraction.init`・`ClothGrip.grab` に
  `backend: CoreBackend = .automatic` を追加し、`.rust` のときだけ Rust を通す（既定の `.automatic` ではオフなので従来どおり Swift）。
  FFI エラー（panic を含む）は既存の Swift 実装へ切り替えて `RustCoreActivity.recordFallback` を記録し、
  `usesRust` と Debug の失敗注入フックで検証できるようにした。`SurfaceInteraction` の `pow(x, 2)` は
  Debug Swift の `powf` と Release Swift の `x*x` を `castor_core_set_swift_debug_math` で切り替える。
  外部 crate は増やしていない。
- テスト: `RustSurfaceParityTests` 13件（全 response の押す→引く→放す→止まる、PartParallax 風リグ、SurfacePatch の
  deform/unproject と境界、BlinkFade の201点グリッドと NaN、ClothGrip、odd timing/値）と `RustSurfaceFallbackTests` 5件（Debug）。
  Rust 単体テストは BlinkFade の同じグリッド・NaN、surface のヒット/パッチ/モーション/ClothGrip、FFI の poison/free/検証。
  Debug の Arils フィルタは47 passed（20 known issues）、Release のフィルタは40 passed（20 known issues）、
  CastorDesktop のフィルタも成功した。
- `rust-module-compare.py --modules surfaceGrip,surfacePatch,surfaceMotion` は各モジュール単独で79出力すべて `same`、
  `fallback=0`。動作記録は `surfaceGrip` 2、`surfacePatch` 76、`surfaceMotion` 1,238。
  A の6モジュールと合わせた9モジュールを一括で比べても、9モジュールとも `same`・`fallback=0` だった。
  フェーズ2で `archiveRead`・`savedPetRead` を足した後の最終比較でも既定は79出力 `same`・`fallback=0` だった。
- 注意: 実画像79出力では、`00040 --at 512,760` の押下点が Swift と同じ `.support` 判定でパッチを作らないため、
  `surfacePatch` の76回は `SurfacePatch.init` の anchor 検証で、`deform`/`unproject` は実画像では走っていない。
  `deform`/`unproject` の一致は合成リグと PartParallax 風リグのテストで確認した。既定オフのため、通常の Release と
  51出力の基準データは B の前後で変わらない。

### 3章の「見本に入れるもの」でまだ通していないもの

比較ツール（10枚・79出力）と単体テストを合わせても、次は実画像の比較では通していない（合成テストだけ、または未確認）。

- 目の「半分」と薄れ始め 0.4・終わり 0.05 の前後: 合成の `RustRasterCoverageTests` では通過。実画像は 0・0.2・既定と GIF の瞬きのみ。
- 首の傾き（`angleZ`）を固定した実画像の比較。左右・上下の向きと `wideHeadMovement` は通した。
- つかむ操作の実画像での服・頭・腕・髪それぞれの個別確認と、放したあとのはね返りの実画像比較
  （実画像は `00040 --at 512,760` の1点と、なでる操作・通常のバネ計算のみ）。
- See-through の `clothPinch` を使う実キャラクター、`followingHair` を分けた髪の実画像比較（合成リグのテストのみ）。
- 奥行きのある実キャラクター、`visualScale` 0.5〜2・`imageFrame`・全体の透明度を振った実画像比較
  （合成テストでは確認済み）。
- おかしな入力のうち、実画像での大きさ0の部品・範囲外の番号・NaN/無限大のポインタ（NaN/無限大のモーション入力は単体テストで確認済み）。
- 時間の「途中で止まる」「4秒空く」「同じ時刻が2回来る」はモーションの単体テストで確認済みで、実画像の GIF/比較ツールでは未確認。

### 確認していないこと・フェーズ3への注意

- Windows 実機・Windows CI、Mac アプリの画面での目視確認、フルパッケージ（Setup・モデル同梱・DMG）、
  Intel Mac（x86_64）向けビルドは未確認。今回も push していないので CI は動かしていない。
- `rust-toolchain.toml` の自動選択は `1.100.1` をダウンロードするため使わず、手元では `RUSTUP_TOOLCHAIN=stable`
  （1.100.1）で実行した。Xcode がパッケージのマニフェスト評価をキャッシュする件はフェーズ0と同じ。
- `layers` は口の中の大きさ0の絵を作るため10枚中10枚で作成が失敗する。`castor_rig_layers_get` が失敗しても Swift に戻らず
  空の層になる。`mouthKeyforms`・`partPlan`・`landmarkLayout` の不一致も残る（known issue 20件）。
- ~~`HoleFiller` は `.rust` を選んだとき、エラーが起きても黙って戻るだけで Swift に切り替わらない。フェーズ3で直す。~~
  フェーズ3準備で修正済み: Rust の失敗は `recordFallback(.holeFiller)` を1回記録し、元の絵を書き換えずに Swift でやり直す。
- Debug Swift から直接 FFI を使う場合は、変形の前に `castor_core_set_swift_debug_math(1)` を呼ばないと
  Release 最適化の `__sincosf_stret` と Debug の別々の sin/cos で回転がわずかにずれる。Swift の包みは Debug で設定する。

## フェーズ2（2026-12-27）の結果

### 準備

1. `surfaceGrip` → `surfacePatch` → `surfaceMotion` を1部品1コミットで `rustByDefault` に追加した。各段階で通常 Release の既定ビルドと全オフ基準の79出力を比較して `same` を確認し、承認一覧のテストも更新した。
2. 動作記録の二重計上を直した。`CoreBackend.runsRust` では数えず、各モジュールの Rust 呼び出しが成功した場所で `recordRust` を1回だけ呼ぶ（`spring`・`sway`・口パク・`ArilsRigPortable` の各部品も含む）。`runsRust` に記録が無いこと、`runsRust` を呼ぶ全モジュールに成功時の記録があることを静的検査で確かめる。フェーズ1の表の B の回数（2・76・1,238）は二重計上だった。
3. 乱数比較ツール `random-compare` を `CastorDesktop` の Rust リンク時だけの開発用実行ファイルとして追加した（`CASTOR_RUST_COMPARE` 付き Release でビルド）。`motion`・`deform`・`raster`・`surface`・`full` を実際に動かし、`full` は全オフ・6部品・9部品で同じハッシュになることを確認。配布用スクリプト・Xcode プロジェクト・CI ワークフローに出てこないことを静的検査する。

### A: `.arils` を読む

- 新規 crate `castor-format`（外部 crate なし）。厳格なバイナリ plist パーサと `AvatarArchive` / `QualityAvatarArchive` / `AvatarRig` の型付き読み込みを実装した。
  `Float` は4バイトまたは正確に表せる8バイトだけ、必須文字列の `$null` は拒否、未知の種類・変形・空の変形・重複キー・循環・自己参照を拒否し、
  使わない項目や使われていないオブジェクトも含めて全表を検査する。`formatVersion: 99` や負の幅など Swift が1枚のとき受け入れる値は Rust も受け入れる。
- C ABI は `castor_format_read_archive` と `castor_format_result_free` の2つだけ。結果は `CFMT` version 1 の1ブロブで、絵は写さず元ファイル内のオフセットと長さだけを返す。
  Swift は `CoreModule.archiveRead` を通し、`AvatarArchive(data:backend:)` / `QualityAvatarArchive(data:backend:)` と `PetSource.loadAsset` で組み立てる。
  `PetSource` は先頭が `bplist00` のときだけ Rust を1回呼んで single/Quality を決め、非 bplist は Rust に渡さず記録も増やさない。
  Rust が失敗したら Swift が読み直し、失敗も含めて Swift の結果を正しい答えにする。
- 上限（すべて `try_reserve` と checked 演算）: 入力 256MiB、結果 32MiB、plist オブジェクト 4,000,000、配列要素 2,000,000、辞書要素 100,000、
  型付き件数 1,000,000、plist 深さ 256、検証ステップ 16,000,000、キー共有 32MiB。入力・結果は実ファイル（最大7.4MB・結果3.93MiB）の約8〜34倍、オブジェクト数はローカル最大577,043の約7倍。
- 検証: 16個の合成フィクスチャ（旧形式・欠落項目・`neckForeground`・NaN/符号付き0・負矩形など）すべて Swift と Rust の全フィールド・順序・テクスチャバイトがビット一致。
  ローカル311個の `.arils` は311/311一致、`v0.3.0`/`v1.1.0` の4アーカイブも4/4一致。79出力は `archiveRead` 単独・既定の両方で `same`、`fallback=0`（`archiveRead rust=68`）。
  51出力はすべて `14d2755` の SHA-256 と一致し、同じ画像から作った `.arils` もバイト同一。書き込み関数は変えていない。
- 壊したファイル（Release、`nice`、100,000変異ずつ、NaN は NaN 同士を同じとみなす）:

| 見本 | 種 | 一致 | 両方拒否 | Rust が厳しい | Rust が甘い | 値が違う |
|---|---:|---:|---:|---:|---:|---:|
| `small-std.arils` | 900000001 | 8,791 | 89,642 | 1,567 | 0 | 0 |
| `small-quality.arils` | 900000002 | 5,582 | 93,496 | 922 | 0 | 0 |
| `small-std-legacy-all.arils` | 900000003 | 7,781 | 90,864 | 1,355 | 0 | 0 |
| `small-quality-legacy-all.arils` | 900000004 | 5,354 | 93,503 | 1,143 | 0 | 0 |

  供給の `format-swift` の生ビットハッシュは NaN のペイロード差で8件 `DIFFERENT` に見えたが、NaN 正規化で全件一致（差は NaN のみ）。重複キー変異は Swift Foundation の受理が実行ごとに揺れるが、Rust は常に拒否するため甘くはならない。
  ツール自己検査として Rust に5つの小さなバグ（8バイト Float の厳密性・未知 kind・index 範囲・pose limits 正規化・全表検査）を入れると、5/5 すべて比較で検出された。

### B: `CastorPet.json` を読む

- `castor-format` だけに `serde`・`serde_json`（`derive`、`float_roundtrip`）を追加した。ローカルキャッシュの固定版:
  `serde` 1.0.230、`serde_core` 1.0.230、`serde_json` 1.0.157、`itoa` 1.0.19、`memchr` 2.8.4、`zmij` 1.0.23（アプリ同梱）、
  `serde_derive` 1.0.230、`syn` 3.0.10、`quote` 1.0.47、`proc-macro2` 1.0.107、`unicode-ident` 1.0.27（ビルド時のみ）。
  `THIRD_PARTY_NOTICES.md` に6つのライセンス（MIT/Apache-2.0、memchr は Unlicense OR MIT、zmij は MIT）を追記し、静的検査を「この版だけ」「外部 crate は `castor-format` だけ」に更新した。
- 読む項目は `document`（`RigDocument`）、`imageData`、`arilsArchiveData`、`qualityArchiveData`、`evasionStyle`。重複キーは拒否、未知項目は無視、base64 は改行・不足 `=`・URL 文字を拒否し余ったビットの0でないものは受理、`float_roundtrip` で小数の最終ビットを保持する。
  共通の Swift 入口 `SavedPetRead` を `PetRuntime` に置き、Mac の `PetCharacterStore`（2か所）と `PetSource` から使う。Mac は `evasionStyle` の未知値を失敗、`PetSource` は同項目を見ない差を保つ。書き込み・`LastPet.json`・名前・UserDefaults は Swift のまま。
- C ABI は `castor_format_read_saved_pet(data, length, flags, out_blob, out_length)` を追加（既存の free を共用、`CFPJ` version 1）。flags bit 0 は Mac の `evasionStyle` 厳格検査。
  上限: 入力 256MiB、結果 256MiB、base64 1項目 192MiB、document.parts 100,000、JSON 深さ 128（すべて `try_reserve`・事前検査）。
- 検証: `json-odd.py` の43ケースは Mac 厳格・PetSource 緩和とも 一致17 / 両方拒否14 / Rust が厳しい12 / Rust が甘い0 / 値が違う0。
  固定種2,000変異×2サンプル×2モードも不合格0。Release 外部検証は各100,000変異×2サンプル×2モード×2種で不合格0。
  79出力は既定（A 有効・B 無効時点）と最後の再確認で `same`、51出力は `14d2755` と一致。
- 性能（Release、交互計測、負荷平均 4.81/6.60/6.13 → 4.67/6.54/6.11）: `small-mac.json` 24.4µs → 10.7µs、`small-win.json` 25.9µs → 9.5µs、
  合成15MB `CastorPet.json` 31.36ms → 17.00ms（ピーク RSS 63.9MB → 47.6MB）。A は10枚のカットアウトで 4.66〜4.90ms → 0.17〜0.26ms、4サンプル・10枚とも RSS は Rust が低い。

### フェーズ2のテスト件数

| 対象 | `=0` | `=1` |
|---|---:|---:|
| Arils | 352 passed | 410 passed（20 known issues） |
| CastorCore | 168 passed | 168 passed |
| CastorDesktop | 111 passed | 140 passed |
| Rust `cargo test --offline --workspace` | — | 90 passed（format 37、ffi 16、gif 3、motion 7、player 17、raster 7、rig 3） |
| Python 4スクリプト | 80 run / 75 passed / 5 skipped（`test_castor_core_rs` 24） | 同左 |

Release の `rust|Rust` フィルタは Arils 50 passed（20 known issues）、CastorDesktop 25 passed。Mac の新規 `SavedPetReadIntegrationTests` を含む `CastorTests` は 49/49 passed。
Release の Mac アプリビルドは成功（`Castor.app` 実行ファイル 19,980,360 bytes、`_castor_*` 91個、`_castor_format_read_saved_pet` を含む）。
Release 構成の Mac テストは既存設定で `-enable-testing` が無く `@testable import Castor` が使えない（変更外）。

### 2026-12-28 追記: 確認後の修正

- `PetSource.loadAsset` の `CastorPet.json` 内の `qualityArchiveData` / `arilsArchiveData` を選んだ `backend` で読むように直した（Windows の既定読み込みでも `archiveRead` が動く）。JSON の `archiveRead` 活動テスト期待値を更新（XML は Swift のまま）。
- `RustArchiveRead.swift` / `SavedPetRead.swift` の文字列デコードを `String(decoding:as: UTF8.self)` にし、先頭 U+FEFF を保持するテストを追加した。
- `SilhouetteDepthEstimator` の二重記録を直し、`RustDepth.estimate` 内の `recordRust(.silhouetteDepth)` を削除した。シルエット深度が1回、リボン深度呼び出しで増えないことをテストで確認した。
- `THIRD_PARTY_NOTICES.md` に serde / serde_core / serde_json / itoa / zmij / memchr の MIT ライセンス本文を追記した（配布前の残件を解消）。
- 再テスト: Arils Debug 410 passed（20 known issues）、CastorDesktop 140 passed、Release フィルタ Arils 50 / CastorDesktop 25。

### 指示と違うやり方をした所・注意

- 準備2の動作記録修正に伴い、フェーズ1の B の回数（2・76・1,238）は二重計上だったと記録した。今は1回だけ。
- 準備3の `random-compare` は供給ソースをそのままコピーし、`CastorDesktop/Package.swift` で Rust リンク時だけの product/target にした。配布物へ入らないことを静的検査する。
- `format-rust` の試作をそのまま製品にせず、`castor-format` で上限・エラー種別・未使用オブジェクト検査・安全な確保を追加した。A の結果ブロブは `CFMT` version 1、B は `CFPJ` version 1、ABI は 2 のまま。A の外部比較では NaN 正規化ハッシュを併設した（生ビット差は NaN のみ）。
- 依存確認のため、サブ作業で `rustup` が `1.100.1-aarch64-apple-darwin` を1回自動インストールした（`RUSTUP_TOOLCHAIN` を付け忘れた `cargo tree`）。crate のダウンロードはなく、以後はすべて `RUSTUP_TOOLCHAIN=stable`・`--offline` で実行した。指示違反として報告する。
- B のテスト用に `CASTOR_SAVED_PET_MUTATION_ITERATIONS` / `CASTOR_SAVED_PET_MUTATION_SEED` を追加した（通常は未設定で2,000・固定種）。

## フェーズ3（2026-12-28）の結果

### 準備

- 失敗の記録: `ArilsRigPortable` の全 Rust 呼び出しで、失敗時に `recordFallback` を1回、成功時に `recordRust` を1回記録するようにした（`RustRigSupport` の Debug 専用スレッドローカル失敗フックで全17モジュールを検証）。
- 失敗時の復旧: `HoleFiller.fillHole` は `.rust` 失敗時に元の絵を変えず Swift でやり直す。`LayerFactory.extract` は層が1つでも取り出せなければ全体を Swift でやり直す（大きさ0の層を返さない）。テスト追加。
- castor-rig の上限: 画像・マスク・深度は1辺 65,535・合計 `2^28` 画素（raster と同じ）、部品 65,536、頂点・点 1,048,576、index・要素 4,194,304、厚み行 65,535、fill_hole 作業格子 65,535。`plane()` は長さを受け取り、写しも含め `try_reserve`、位置計算は checked。上限超過は `CASTOR_INVALID_ARGUMENT`、割り当て失敗は `CASTOR_INTERNAL_ERROR` で出力を変えない。doc の上限表にも追記。
- 比較の道具: `RigCompare` を Rust リンク時だけの開発用実行ファイルとして追加（依存 `PetRuntime`・`ArilsPortable`、配布物除外を静的検査）。`rust-module-compare.py` は `CoreModule` からモジュール名を読み、背景付き10枚（flat backdrop）を追加、両側 `subjectNotFound` を同じと数える（89出力）。
- 準備前の79出力・51出力（`14d2755` と一致）と準備後の89出力・51出力を確認済み。

### A: 一致していた13部品

`downscale` → `subjectMask` → `maskRefinement` → `maskFusion` → `subjectCandidates` → `faceEstimate` → `faceReview` → `holeFiller` → `silhouetteDepth` → `ribbonDepth` → `bindingDepth` → `pairColor` → `integrity` を1部品1コミット（13コミット）で既定オンにした。
RigCompare 500シード（10 cutouts）で対象行はすべて `different=0 / not-Rust=0`（split irises 34、hidden eyes 161）。各段階の通常 Release `pet-rig` の `.arils` は10枚すべて `14d2755` と SHA-256 一致。
`maskRefinement` と `silhouetteDepth` は10枚の経路では0回のため RigCompare とパリティテストで判定した。

### B: 古い4部品を `14d2755` へ

- `landmarkLayout`: 隠れた目の閾値・信頼度からの除外・空 landmarks・hidden フラグを移植。
- `partPlan`: 頭頂の延長（中央6割・25列・最大0.3倍、collar は延長前）、口の縮小（頭の0.25/0.7倍、中心固定・延長後の頭基準）、hidden 引き継ぎ。
- `mouthKeyforms`: 4形状（開き0/1 × 形−1/1）に変更し、`mouthCavityKeyforms` / `mouthCavityRect` を追加（`backend:` 追加、旧 `castor_rig_mouth_warp_offsets` 廃止）。
- `layers`: body の頭の後ろ補修（`subjectBlur` と `clearBacking(headMoves:true, side:nil)`）、mouth の黒い穴描画を削除、新 `mouthCavity`、hidden eye は同じ大きさの空画像、`PupilSplit.split`（8点曲線、全 visible 成功時のみ、overlay 差し替え）、11層・`out_present`・`pupil_travel` を追加。`CastorLayerPlan` に hidden フラグ等を足し ABI を更新。
- `withKnownIssue` 20件をすべて外し、普通のテストにした。RigCompare 10,000シード（2分割並列）で B 行は全行 `different=0 / not-Rust=0`（split irises 251/256、hidden eyes 1,424/1,447）。10 cutouts `.arils` 10/10 一致、89出力 same、51出力一致。`rig_real` 42/42 PASS・fallback0。Rust に5つの小さなバグを入れた一時複製は5/5検出。

### C: 新規4部品

`matteCleanup`（`MatteCleanup.apply` と `RigLayerBuilder.sourceBakingCleanedMask`）、`mascotFace`（`MascotFaceEstimator.layout`）、`followingHair`（検出・切り取り・修復・キーフォーム）、`poseSweep`（`PoseSweepValidator.validate` 全体を Rust 化し1回だけ記録）を追加し、順に既定オンにした（ABI 6→10）。
- RigCompare 10,000シード（2分割並列）: 全行 `different=0 / not-Rust=0`（split irises 249/282、hidden eyes 1,424/1,447、following hair side layers 20,000）。C 行の `mascotFace`・`matteCleanup.apply/build`・`followingHair` は各10,000、`poseSweep` 980。
- ツール自己検査: Rust に5つの小さなバグを入れると `matteCleanup.build` 200/200、`mascotFace` 174/200、`followingHair` 200/200・200/200、`poseSweep` 9/9 で検出。
- 10 cutouts `.arils` 10/10 一致、Quality 4組 4/4 一致、89出力 same（fallback0）、51出力 51/51 一致。
- `rig_real`（全34モジュール、32 cutouts + 10 flat = 42入力。口パクは rig 経路で0回）最終4行:
  `Rust calls: downscale=84 faceEstimate=84 faceReview=186 landmarkLayout=80 layers=42 mascotFace=84 maskFusion=10 matteCleanup=20 mouthKeyforms=126 partPlan=42 poseSweep=42`
  `moving irises: 14  hidden eyes: 2`
  `model answers: 134  model inputs changed by Rust: 0`
  `PASS: 42 of 42 same, fallback=0`

### 口パクの2部品（フェーズ3の追記）

`lipSyncAnalyzer` と `lipSyncTimeline` を、1024点の基数2 FFT（外部 crate なし）に替えた。回転の表と Hann の窓は `f64` で作って `f32` に丸め、1回だけ保持する（Rust は `OnceLock`、Swift は `static let`）。Windows 用の Swift `portableAnalyze` も同じ計算にし、Rust とビット単位で一致する既存テストはそのまま通る。古い1ビンごとの DFT（`hann_window` / `bin_power` と `hann` 引数）は Rust から外した。`timeline` は窓を作る所で有限でない標本を0にし、`LipSyncAnalyzer.analyze` / `LipSyncTimeline.analyze` は Rust 失敗時に `recordFallback` を1回記録して Swift でやり直す。2つとも `rustByDefault` に追加した。

`LipCheck`（Release、3回の範囲）:

| | Swift（Accelerate） | Rust（今回） |
|---|---:|---:|
| 12秒の声 16kHz | 2.10〜3.68 ms | 3.3〜5.4 ms |
| 12秒の声 22.05kHz | 1.98〜2.70 ms | 3.4〜4.9 ms |
| 12秒の声 24kHz | 1.87〜3.85 ms | 3.3〜4.5 ms |
| 12秒の声 44.1kHz | 2.08〜2.69 ms | 3.3〜3.5 ms |
| 12秒の声 48kHz | 2.15〜2.61 ms | 3.4〜3.9 ms |
| 1フレーム | 0.002〜0.004 ms | 0.006〜0.012 ms |

5レート・3,600フレームでの Accelerate との最大差は `open` 2.1e-7、`form` 3.0e-7（合格条件 1e-6 以内）。無音、1サンプル、NaN 1つ、無限大1つ、低い/高い標本レート、大きい音、1fps、1000fps の入力でもフレーム数と NaN の出方は Swift と同じで、有限値の最大差は 5.96e-7 だった。通常 Release の `LipCheck` は動作記録がコンパイルされないため `rust 0 fallback 0` と表示するが、Debug の `RustLipSyncFallbackTests` で成功時 `rust=1 / fallback=0`、強制失敗時 `rust=0 / fallback=1` を確認した。

### サイズ上限（フェーズ3で追加）

| 対象 | 上限 |
|---|---:|
| 画像・マスク・深度（castor-rig） | 1辺 65,535、合計 `2^28` 画素（raster と同じ） |
| 部品 / 頂点・点 / index・要素 | 65,536 / 1,048,576 / 4,194,304 |
| 厚み行 / fill_hole 格子 | 65,535 / 65,535 |
| rig blob / poseSweep 点 / UV | 256 MiB / 65,536 / 1,048,576 |
| 新しい C 窓口の入力写し | すべて `try_reserve`、上限超過は INVALID_ARGUMENT、割り当て失敗は INTERNAL_ERROR |

### テスト件数（フェーズ3終了時）

| 対象 | `=0` | `=1` |
|---|---:|---:|
| Arils | 352 passed | **429 passed（known issues 0）** |
| CastorCore | 168 passed | 168 passed |
| CastorDesktop | 111 passed | 145 passed |
| Mac アプリ `CastorTests` | — | 49 passed |
| Rust `cargo test --offline --workspace` | — | **105 passed**（ffi 26、format 37、gif 3、motion 7、player 17、raster 7、rig 8） |
| Python 4本 | 82 run / 77 passed / 5 skipped（core 26） | 同左 |

Arils/CastorDesktop の Release 構成でも成功（Debug 専用 fallback テストを除く Arils 406、Desktop 141）。Xcode Release arm64 ビルド成功、strip 後に個人パスなし・`_castor_*` 105個。

### メモリ（Release、nice、3回の最小値、負荷平均 4.5〜5.0）

`layers` の入力写しをやめた後の、切り抜き10枚のピーク RSS（`/usr/bin/time -l`）と最速時間。出力 `.arils` は全件で `14d2755` と同一 SHA-256。

4096×4096（長い辺を4096へ拡大）:

| 画像 | `14d2755` ms | 今回 ms | `14d2755` RSS kB | 今回 RSS kB | RSS 差 |
|---|---:|---:|---:|---:|---:|
| `00003` | 1,248.7 | 1,073.1 | 1,471,312 | 1,466,656 | -0.3% |
| `00012` | 2,212.1 | 1,941.9 | 2,313,328 | 2,211,488 | -4.4% |
| `00019` | 1,646.3 | 1,480.5 | 1,700,656 | 1,661,136 | -2.3% |
| `00027` | 1,621.6 | 1,458.9 | 1,783,056 | 1,725,840 | -3.2% |
| `00040` | 640.1 | 577.9 | 700,016 | 698,544 | -0.2% |
| `00118` | 1,198.4 | 1,012.4 | 1,384,832 | 1,384,800 | -0.0% |
| `00155` | 1,236.5 | 1,119.9 | 1,140,992 | 1,078,272 | -5.5% |
| `00230` | 2,167.7 | 1,952.3 | 1,963,728 | 1,959,488 | -0.2% |
| `00280` | 1,618.8 | 1,447.1 | 1,724,816 | 1,710,768 | -0.8% |
| `00301` | 1,475.1 | 1,272.9 | 1,393,472 | 1,387,584 | -0.4% |

10枚すべてで `14d2755` 比 +0% 以内（最小 -5.5%）。修正前は4〜5枚で +5% を超えていた。

1024×1024:

| 画像 | `14d2755` ms | 今回 ms | `14d2755` RSS kB | 今回 RSS kB | RSS 差 |
|---|---:|---:|---:|---:|---:|
| `00003` | 182.9 | 147.3 | 115,616 | 134,448 | +16.3% |
| `00012` | 263.6 | 211.8 | 161,440 | 161,888 | +0.3% |
| `00019` | 221.3 | 185.0 | 134,576 | 144,240 | +7.2% |
| `00027` | 230.0 | 184.8 | 126,160 | 137,824 | +9.2% |
| `00040` | 115.7 | 98.1 | 70,048 | 81,984 | +17.0% |
| `00118` | 178.2 | 145.5 | 112,000 | 125,456 | +12.0% |
| `00155` | 188.0 | 154.8 | 97,744 | 108,368 | +10.9% |
| `00230` | 277.9 | 221.9 | 151,536 | 165,168 | +9.0% |
| `00280` | 219.9 | 181.8 | 139,936 | 147,248 | +5.2% |
| `00301` | 223.6 | 171.1 | 111,664 | 120,800 | +8.2% |

1024 は既存 A/B/C の Rust バッファぶん増える（`layers` の写しをやめても変わらない）。zero-use（実画像の経路で0回）: `maskRefinement`、`silhouetteDepth`、`ribbonDepth`、`bindingDepth`、`pairColor`、`followingHair` は専用テスト・RigCompare で検証。

### 確認していないこと・注意

- Windows 実機・Windows CI、Mac 画面での目視、Intel Mac、本人の実設定/保存データは未確認（push なし）。
- Xcode の素の Release バイナリはリンカーが静的アーカイブ member の絶対パスを含むため、配布時と同じ strip 後に個人パスなしを確認した。
- `docs/RUST_MIGRATION.md` の旧フェーズ3注意（layers の失敗、`layers_get` の空層、HoleFiller 無言リターン）は本フェーズで解消済み。

## フェーズ4（2026-12-28）の結果

### 準備

- Windows CI の修正（`9fb4ffc`）を取り込んだ状態で、Rust の静的ライブラリを作り直し、テストを通した。
- `castor-infer` ワークスペース crate を追加した（直接の依存は `castor-rig` だけ、外部 crate なし）。準備では共通のサイズ上限 (`limits.rs`) と `PartModelDescription` の範囲検査 (`description.rs`)、C ABI の足場だけを置いた。カーネル（`segmentation` / `faceDetect` / `partDecompose` / `partRepair` / `partDepth` / `partParallax`）はまだ入っていない。
- `castor_infer.h` を追加し、`castor_core.h` から読むようにした。C ABI は画像上限を調べる `castor_infer_check_image` と、panic 後に再利用を止めるための `CastorInferWork` のハンドル土台（`castor_ffi!` の `handle(...)`）だけ。ABI は 10 から 11 に上げ、ヘッダーと `castor_core_abi_version()`、Swift の `CoreABIVersion` の照合テストを合わせた。
- Swift: `ArilsInference` と `ArilsPartInference` に `ArilsCore`・`rustDependency`・`rustSwiftSettings` を足した（既存の `-O` はそのまま）。`CoreModule` に `segmentation`・`faceDetect`・`partDecompose`・`partRepair`・`partDepth`・`partParallax` を足したが、`rustByDefault` には入れていない（40件中34件が既定オンのまま）。`AnimeFacePipeline`・`AnimeSegmentationPipeline`・`PartDecomposer`・`PartDepthModel` の init に `backend: CoreBackend = .automatic` を足した。Debug 専用のスレッドローカル失敗フック `RustInferTestHooks`（`failNext(_:after:)` で何回目の受け渡しで失敗させるかを指定）を追加し、Release では無効にした。`PartParallax.apply` とその C 窓口は C の段階で足す。
- 比較の道具: `InferCompare`（`infer-compare`）を RigCompare と同じく `CASTOR_RUST_CORE` 有効時だけの開発用実行ファイルとして追加した（依存 `PetRuntime`・`ArilsPortable`、配布物・CI には入れないことを静的検査）。Python の `infer_compare.py`・`infer_real.py`、`parts.json`・`depth.json` はリポジトリに入れていない。
- サイズ上限: 画像は1辺 65,535・全体 `2^28` 画素、モデル入力・出力は1つ `2^28` 値、部品 1024、候補 `2^20`、タイル `2^18`。`PartModelDescription.validate` と同じ範囲を Rust でも検査する。画像サイズの確保は `try_reserve` と checked 演算を通す。
- 確認:
  - `cargo test --offline --workspace`: 115 passed（ffi 28、format 37、gif 3、infer 6、motion 7、player 17、raster 7、rig 10）
  - `swift test --package-path Arils`: `=1` 429 passed、`=0` 352 passed。Release（`-c release -Xswiftc -enable-testing --filter "rust|Rust"`）55 passed。
  - `swift test --package-path CastorDesktop`: `=1` 145 passed、`=0` 111 passed。Release の同フィルター 30 passed。
  - Python 4本: 82 run / 77 passed / 5 skipped（core 26、distribution 40 中5 skipped、bridge 6、windows neural 10）
  - `CASTOR_RUST_CORE=1` の Release ビルド（Arils、CastorDesktop 全 product）成功。`-Xswiftc -DCASTOR_RUST_COMPARE` の Release で `infer-compare` をビルドし、2シードの Swift だけの実行（`infer_compare.py BUILD PICTURES 0 2 ""`）で12段階すべて `0 different` を確認した。ただしモジュール名が空のためツールは `NEVER RAN:` を出して終了コード 1（まだ Rust のカーネルがないため）。
- 未確認: Windows 実機・Windows CI（push していない）、A/B/C のカーネルと比較（次の段階）、本物のモデルでの比較。

### A-1: `segmentation`

- Rust: `castor-infer/src/segmentation.rs` に Swift `AnimeSegmentationPipeline.swift`（14d2755）の移植を入れた。`letterbox`（縦長・横長・正方形、切り捨てと中央寄せ）、`downsample`（縮小は面積平均・拡大は双線形、重みと累積は `f64`、四捨五入）、`resize_crop`（`f32`、画素中心、0...1 に clamp）、`prepare_input`（RGBA8 から `[1, 3, 1024, 1024]` の `byte / 255`、余白 0）、`finish_probability`（答えの長さ `1024*1024` と有限を確認してから resize、NaN・無限大は失敗）。新しい crate は足していない（直接依存は `castor-rig` だけ）。
- C ABI: `castor_infer.h`（正本と写し）に `CastorInferWork` の create / destroy、モデル依頼の取得（model・input・output 名と入力 shape）、`castor_infer_segmentation_begin` / `write_input` / `finish`、`castor_infer_segmentation_downsample` を足した。ハンドルは `handle(...)` でラップし、パニック後は poisoned にして destroy だけ動く。箱・元画像・入力・答えの長さ・上限は Rust でもう一度調べ、失敗時は出力を書かない。C ABI の形が変わったので ABI を 11 から 12 に上げ、ヘッダー・`castor_core_abi_version()`・Swift の照合テストを合わせた。
- Swift: `AnimeSegmentationPipeline.probability` は `backend.runsRust(.segmentation)` のとき、Rust がモデル名・入出力名・入力形状を返し、Swift が入力配列を用意して Rust が直接書き込み、Swift がモデルを動かして答えを貸し、Rust が結果を直接書く。モデルエラーと答えの大きさ違いは今のエラーをそのまま外へ出し、`recordFallback` しない。Rust の失敗（panic・上限・確保・NaN・無限大・フック）だけを `RustInferFailure` として捕まえて `recordFallback` を 1 回記録し、同じ公開入口を Swift で最初からやり直す。成功は `recordRust` を 1 回。静的 `downsample` にも `backend: CoreBackend = .automatic` を足し、Rust が失敗したら Swift でやり直して 1 回数える。元の Swift 実装はそのままフォールバックとして残した。
- テスト: Rust `castor-infer` に Swift の実装から作った goldens（`downsample` 5 ケース、`resize_crop` 3 ケース、`prepare_input`）と letterbox・上限・NaN の検査、`castor-ffi` にダウンサンプルとハンドオフ（begin → request → write_input → finish）、状態・上限・poison・NaN で出力を変えない検査を足した。Swift は Debug の `RustInferTestHooks` で最初・途中（`after: 1` の 2 回目）・最後の受け渡しと静的 `downsample` の失敗、モデルエラー、答えの大きさ違い、NaN を確かめるテストを Arils と CastorDesktop に足し、CastorDesktop に固定種 20 回のパリティテスト（Windows CI でも動く）を足した。Arils の固定種パリティは非中央のボックスも含む。
- `infer_compare.py`（Release、`-DCASTOR_RUST_COMPARE`）:
  - 300 シード（`0 300 segmentation`）: `segmentation.downsample` 300 compared / 0 different、`segmentation.probability` 300 compared / 0 different、`segmentation: rust=1800 fallback=0`、`SAME`（終了コード 0）。
  - わざと入れた小さな間違い: 一時複製の `resize_crop_into` の縦の画素中心 `y + 0.5` を `y + 0.25` に変えてビルドすると、40 シードで `segmentation.probability` が 40 different（`seeds [0, 1, 2, 3, 4, 5, 6, 7]`）、`DIFFERENT`（終了コード 1）。同じ版の 2 シードでも 2 different で終了コード 1。複製は削除済み。
  - `time segmentation`（6 枚、本番サイズ、3 回交互の最小値、ネットワーク時間を除く、負荷平均 3.7）: `segmentation` Swift 81.0 ms / Rust 77.0 ms（-4.9%）、ピークメモリ Swift 974.7 MB / Rust 974.7 MB（+0.0%）。同じ実行の他の段階は -1.1〜+0.9% の範囲。合格条件（+3% 以内・メモリ +5% 以内）を満たす。
- テスト件数（A-1 終了時）: Rust `cargo test --offline --workspace` 124 passed（ffi 31、format 37、gif 3、infer 12、motion 7、player 17、raster 7、rig 10）。Arils `=0` 352 / `=1` 431、CastorDesktop `=0` 111 / `=1` 147、Release の `rust|Rust` フィルタ Arils 56 / CastorDesktop 31、Python 4 本 82 run / 77 passed / 5 skipped（core 26、distribution 40 中 5 skipped、bridge 6、windows neural 10）。
- 未確認: 本物のモデルでの `infer_real.py`（A-2 の後）、A-2 以降の顔・部品・奥行き・視差、Windows 実機・Windows CI（push なし）、Mac 画面での見た目。

### A-2: `faceDetect`

- Rust: `castor-infer/src/face.rs` に Swift `AnimeFacePipeline.swift`・`AnimeFaceMath.swift`（14d2755）の計算を移植した。keep-ratio resize（cv2 INTER_LINEAR、8ビット丸め）→ normalize/pad、RPN の base anchors・decode、安定な降順 sort（同点は元の順）→ レベルごとの NMS（0.7）→ 全体の安定 sort → 上位 1000、RoI level 判定と bilinear tap、box head の decode（stds 0.1/0.1/0.2/0.2）・face/background softmax・score 0.05 超・multiclass NMS（0.5）→ 上位 100、1.1 倍ボックス（mmdet の +1）・landmark crop（1.25 padding、1/32 量子化、ゼロ境界）・normalize、28 枚の heatmap の DARK 復号（11-tap ガウス、argmax 同点は最初、Hessian 補正）と座標変換。`smin`/`smax`・`rounded()`（半分は遠い方へ）・標準の `exp`/`log`/`log2`/`sqrt`・FMA なしを守った。新しい crate・外部 crate は足していない。
- モデルの境目: Rust が `AnimeFaceFeatures`（input `image`、14 出力、shape `[1, 3, padH, padW]`）→ `AnimeFaceBoxHead`（input `roi_features`、`class_logits`/`box_deltas`、shape `[N, 256, 7, 7]`）→ `AnimeFaceLandmarks`（input `crop`、`heatmaps`、shape `[1, 3, 256, 256]`）を順に求め、Swift が入力配列を用意して Rust が直接書き込み、Swift が動かしたモデルの答えを `CastorInferTensorView` のポインタで借りる。特徴マップ 14 本は features_finish で形と RPN 値の有限性を確かめて提案・NMS の結果だけを保存し、box 入力の RoIAlign は P2..P5 を借りる write_box_input の同じ呼び出しの中で行う（約70MBの特徴マップを Rust に保持しない）。顔候補が無ければ box head を動かさず、box 候補が残らなければ landmark を動かさず、`CASTOR_INFER_FACE_NONE` で nil を返す（fallback にしない）。
- 失敗: Rust の失敗（panic・上限・確保・NaN・無限大・答えの shape/length 違い・フック）は `RustInferFailure` で `recordFallback(.faceDetect)` を1回記録し、`detect` 全体を Swift でやり直す。モデルのエラーは今のエラーをそのまま外へ出し、fallback しない。成功（顔なしの nil を含む）は `recordRust(.faceDetect)` を1回。元の Swift 実装は fallback として変更せず残した。
- C ABI: `castor_infer.h`（正本と写し）に `CastorInferTensorView`、`CASTOR_INFER_FACE_NONE`、複数出力名の取得（`castor_infer_work_request_output_count` / `_at`）、`castor_infer_face_begin` / `write_features_input` / `features_finish` / `write_box_input` / `box_finish` / `write_landmark_input` / `landmark_finish` を足した。ハンドルは `handle(...)` で包み、パニック後は poisoned にして destroy だけ動く。答えの数・rank・shape・長さ・有限性と上限は Rust でもう一度調べ、失敗時は出力を書かず、index 計算は checked 演算と `try_reserve` を通す。C ABI の形が変わったので ABI を 12 から 13 に上げ、ヘッダー・`castor_core_abi_version()`・Swift の照合テストを合わせた。
- テスト: Rust `castor-infer` に Swift 実装から作った goldens（anchors、decode、NMS の同点順、roiLevel、RoIAlign taps と pooled 値、ガウスカーネル、blur、DARK heatmap（同点・非正・NaN）、resize、crop、画像 plan）と入力検査、`castor-ffi` に features → box head → landmarks のフル handoff・顔なし 2 経路・形状/長さ/NaN 拒否・出力不変・poison の検査を足した。Swift は Debug の `RustInferTestHooks` で最初・途中・最後の受け渡し（`after: 0/1/2`）、モデル失敗、形状違い（features/box/landmarks）、NaN（同 3 か所）、顔なし 2 経路、`recordFallback` の回数を Arils と CastorDesktop に足し、CastorDesktop に固定種 20 回（Arils は 6 回）のモデル入力と顔のビット一致パリティテスト（Windows CI でも動く）を足した。
- `infer_compare.py`（Release、`-DCASTOR_RUST_COMPARE`）:
  - 有効化前 300 シード（`0 300 faceDetect`）: `faceDetect.face` 100 compared / 0 different、`faceDetect.networkInputs` 100 compared / 0 different（顔 96・顔なし 4）、`faceDetect: rust=100 fallback=0`、`SAME`（終了コード 0）。
  - わざと入れた小さな間違い: 一時複製の `axis_taps` の画素中心 `dst + 0.5` を `dst + 0.25` に変えてビルドすると、30 シードで `faceDetect.networkInputs` が 10 compared / 10 different（`seeds [0, 3, 6, 9, 12, 15, 18, 21]`）、`DIFFERENT`（`faceDetect.face` は 0 different）。複製は削除済み。
  - A 終了 1,000 シード（`0 1000 segmentation,faceDetect`）: `faceDetect.face` 334 compared / 0 different、`faceDetect.networkInputs` 334 compared / 0 different、`segmentation.downsample` 1000 compared / 0 different、`segmentation.probability` 1000 compared / 0 different、`segmentation: rust=6000 fallback=0`、`faceDetect: rust=334 fallback=0`、`SAME`（終了コード 0）。
  - `time segmentation,faceDetect`（6 枚、本番サイズ、3 回交互の最小値、ネットワーク時間を除く、負荷平均 4.2）: `faceDetect` Swift 211.0 ms / Rust 172.0 ms（-18.5%）、`segmentation` Swift 78.0 ms / Rust 74.0 ms（-5.1%）、ピークメモリ Swift 974.9 MB / Rust 970.6 MB（-0.4%）。他の段階は -0.9〜+0.0% の範囲。合格条件（+3% 以内・メモリ +5% 以内）を満たす。
- 本物のモデル（`infer_real.py`、Windows と同じ ONNX Runtime の道すじ、作業フォルダーは削除済み）: 16 枚中 16 枚一致・0 拒否、`segmentation: rust=8 fallback=0`、`faceDetect: rust=16 fallback=0`、`SAME`。
- Mac の Core ML の道すじ（`rig_real.py`、作業フォルダーは削除済み）: `Rust calls: faceDetect=84 segmentation=10`、`model answers: 134 model inputs changed by Rust: 0`、`PASS: 42 of 42 same, fallback=0`。
- フェーズ3までの出力: 通常 Release の既定ビルド（`segmentation`・`faceDetect` を含む36モジュール）を保存済み `baseline-bin` の全オフと `rust-module-compare.py --modules default` で比べ、89 出力すべて `same`（difference 0、通常 Release のため activity は空）。`rust-migration-baseline.py --repeat 1` の 51 出力は保存済み `14d2755` summary と 51/51 ハッシュ一致・安定。
- Xcode Release（arm64、`CODE_SIGNING_ALLOWED=NO`）ビルド成功。`Castor.app/Contents/MacOS/Castor` は 20,552,664 bytes、`nm -gU` の `_castor_*` は 125 個（新しい `castor_infer_face_*` 7 個と `castor_infer_work_request_output_count` / `_at` を含む）。配布時と同じ `strip -S -x` 後のコピーに個人のホームディレクトリのパスなし（素のバイナリは従来どおり Swift モジュールの絶対パスを含む）。
- テスト件数（A-2 終了時）: Rust `cargo test --offline --workspace` 129 passed（ffi 33、format 37、gif 3、infer 15、motion 7、player 17、raster 7、rig 10）。Arils Debug `=0` 352 / `=1` 434、Release `=1` 408。CastorDesktop Debug `=0` 111 / `=1` 150、Release `=1` 143。CastorCore Debug `=0` 168 / `=1` 168、Release `=1` / `=0` 168。Python 4 本 82 run / 77 passed / 5 skipped（core 26、distribution 40 中 5 skipped、bridge 6、windows neural 10）。Mac アプリは `xcodebuild test -only-testing:CastorTests` 成功（49 件、ソースの `@Test` 全件）。CastorCore の既存 timing テスト 1 件だけ最初の `=1` 実行で 1 回ぶれて落ち、再実行で 168 passed（今回の変更箇所とは無関係）。
- 未確認: B/C の部品、Windows 実機・Windows CI（push なし）、Mac 画面での目視、Intel Mac。

### B-1: `partDecompose`

- Rust: 先に `castor-infer/src/resampler.rs` へ Swift `PartResampler.swift`（14d2755）を移植し、単体の goldens で確認してから `castor-infer/src/part.rs` の `PartDecomposer` を移植した。resampler は box / bilinear / lanczos、係数を `f64` で計算して最後に `f32` へ丸め、縮小が縦横で `shrinkY > 0 && shrinkY > shrinkX * 2` のときだけ縦→横、8 ビットは各パスの間で `rounded()`（0 から遠い方へ）と 0...255 clamp、重み加算は同じ順・FMA なし。part は `ST_RECT` canvas（被写体 box + 2%、multiple、pad、前乗算 lanczos/bilinear 8 ビット、straight へ戻す）、letterbox、`resizeLayer`（前乗算 bilinear → straight clip）、`factorDown`（box、clip なし）、`factorUp` / `factorUpAlpha`（bilinear、0...1 clamp）、head 検出と `headCropRule`・head crop の lanczos 8 ビット入力、深度入力のフレームアルファ（box、偶数丸め）、refiner の tile 位置・feather・端パディング・cull（cull されたタイルも weights には先に加算）・`refinerBatch` ごとのバッチ・タイル加算順・`denom = weight > 1e-6 ? weight : 1e-6`、`drawOrder` 逆順から body の `head` を除いた順、`face` の直前の `transmissionAtFace`、body `head` の `isBodyHead`（`other = top1`）と最後の仕上げ、drawOrder に無い部品の後回し（transmission 0）、`mixVisible`、`transmission *= 1 - alpha`、頭が見つからないときは head モデルを動かさず head 部品を 0 に、`keepsDepthInput` の frame/picture/alphas を再現した。頭の cropThreshold は Swift と同じく head 説明の `cropThreshold ?? 15/255` を使う。新しい crate・外部 crate は足していない。
- モデルの境目: Rust が body（`[1,4,bodyH,bodyW]`）→ 頭があれば head（`[1,4,headH,headW]`）→ refiner のバッチ（`[1,12,tile,tile]` を最大 `refinerBatch` 枚、通常 8）を順に求め、Swift が配列を用意して Rust が直接書き込み、Swift がモデルを動かして答えをポインタで貸す。refiner は 1 バッチ分だけ入力を作り、回答はバッチごとに検証して同じ順で累積する（Swift 版が 1 部品分を先に作るのに対しメモリは減る）。要求のバッチ数は `castor_infer_work_request_batch_count` で返す。
- 失敗: Rust の失敗（panic・上限・確保・NaN・無限大・答えの長さ違い・フック）は `PartRustFailure` で `recordFallback(.partDecompose)` を1回記録し、`decompose`（およびそれを呼ぶ `repairBacking`）全体を Swift でやり直す。モデルのエラーは今のエラーをそのまま外へ出し、fallback しない。答えの長さは Swift 側の既存 guard（body/head は `unexpectedOutput("\(output) size")`、refiner は `unexpectedOutput("refined tile")`）で先に調べ、Rust 側でも長さと有限性を再確認する。空画像は `emptyImage`、不正画像は `invalidImage` をそのまま返し、数えない。取り消しは `decompose` だけが受け取り、モデルを動かす前と後に毎回調べて `CancellationError` を投げ、fallback しない（Swift より細かい）。成功は顔なし・refiner 0 枚を含め `recordRust(.partDecompose)` が1回。元の Swift 実装は `decomposeInSwift` として変更せず残した。タイミングは 6 つの名前（`body_ms` `head_ms` `refiner_ms` `refiner_tiles` `refiner_model_ms` `total_ms`）を残し、時間は Swift 側で測る（`refiner_tiles` は Rust の実測）。
- C ABI: `castor_infer.h`（正本と写し）に `CastorInferStudentDescription`・`CastorInferRefinerDescription`・`CastorInferPartDescription`（タグと drawOrder は NUL 区切りの UTF-8 バッファと件数）、`CastorInferPartMapping`・`CastorInferPartInfo`、`CASTOR_INFER_PART_EMPTY=5`、`castor_infer_work_request_batch_count`、`castor_infer_part_decompose_begin` / `write_body_input` / `body_finish` / `write_head_input` / `head_finish` / `write_refiner_input` / `refiner_finish` / `info` / `take_layer` / `take_canvas` / `take_depth_picture` / `take_depth_alpha` を足した。ハンドルは `handle(...)` で包み、パニック後は poisoned にして destroy だけ動く。C ABI の形が変わったので ABI を 13 から 14 に上げ、ヘッダー・`castor_core_abi_version()`・Swift の照合テストを合わせた。`take_*` はコピー後に Rust 側のバッファを解放する（ピークを増やさない）。
- テスト: Rust は resampler の Swift goldens（係数 4 ケース・resample の Pillow 値とハッシュ、8 ビット縦先行・4 チャンネル、上限）、`castor-ffi` に part のフル handoff（body → head → refiner バッチ、要求の確認、間違った長さ・NaN・バッチ超過・順序違いを拒否して状態を壊さない、info・take の長さ/二重取得、空画像・head なし・poison）を足した。Swift は Arils に固定種のパリティ（基本 + 7 変化: head なし、drawOrder から nose/face/head を外す、factor 2/3/4、tile 16/32/64、multiple 1〜64、全 cull、極小画像、横長）と Debug の失敗テスト（最初・途中・最後の handoff、model 失敗、答えの大きさ違い、NaN 3 か所、取り消し、head なし、空/不正画像、`repairBacking`、`recordFallback` / `recordRust` 回数）を足し、CastorDesktop に固定種 20 回のパリティ（モデル入力ハッシュ、refiner バッチ列、全レイヤー・canvas・mapping・headBox・深度入力）と Debug のエラー/フック/回数テストを足した。`ArilsPartInferenceTests` に `ArilsCore` と `rustSwiftSettings` を足した。
- 有効化前 300 シード（`0 300 segmentation,faceDetect,partDecompose`、Release `-DCASTOR_RUST_COMPARE`）: `faceDetect.face` 100 compared / 0 different、`faceDetect.networkInputs` 100 / 0、`partDecompose.studentInputs` 300 / 0、`partDecompose.tiles` 300 / 0、`partDecompose.layers` 300 / 0、`partDecompose.depthInput` 300 / 0、`partRepair`・`partDepth`・`partParallax.layers`・`partParallax.rig`・`segmentation.downsample`・`segmentation.probability` 各 300 / 0、`segmentation: rust=1800 fallback=0`、`faceDetect: rust=100 fallback=0`、`partDecompose: rust=300 fallback=0`、`SAME`（終了コード 0）。
- わざと入れた小さな間違い: 一時複製の `compute_canvas` の余白 `0.02` を `0.03` に変えてビルドすると、30 シード（`partDecompose`）で `partDecompose.layers` 17 different（`seeds [2, 4, 5, 6, 8, 10, 11, 12]`）・`studentInputs` / `tiles` / `depthInput` 各 13 different・`partDepth` 8 different・`partParallax` / `partRepair` 13 different、`DIFFERENT`（終了コード 1）。複製は削除済み。
- `time segmentation,faceDetect,partDecompose`（6 枚、本番サイズ、3 回交互の最小値、ネットワーク時間を除く、負荷平均 3.2）: `partDecompose` Swift 3289.0 ms / Rust 2017.0 ms（-38.7%）、`faceDetect` Swift 220.0 ms / Rust 177.0 ms（-19.5%）、`segmentation` Swift 79.0 ms / Rust 76.0 ms（-3.8%）、`partDepth` 11.0 / 11.0（+0.0%）、`partParallax` 2360.0 / 2377.0（+0.7%）、ピークメモリ Swift 974.7 MB / Rust 916.7 MB（-6.0%）。合格条件（+3% 以内・メモリ +5% 以内）を満たす。
- `partDecompose` を `rustByDefault` に追加した（40 件中 37 件が既定オン）。承認済み一覧の 3 か所（`CoreBackendTests`・`RustSurfaceFallbackTests`・`scripts/tests/test_castor_core_rs.py`）を同じ一覧に更新し、静的検査 26 本が通った。
- テスト件数（B-1 終了時）: Rust `cargo test --offline --workspace` 134 passed（ffi 35、format 37、gif 3、infer 18、motion 7、player 17、raster 7、rig 10）。Arils Debug `=0` 352 / `=1` 444、Release `=1` 410 / `=0` 351。CastorDesktop Debug `=0` 111 / `=1` 152、Release `=1` 144 / `=0` 111。CastorCore `=1` / `=0` 168。Python 4 本 82 run / 77 passed / 5 skipped（core 26、distribution 40 中 5 skipped、bridge 6、windows neural 10）。
- 未確認（B-1 終了時点）: B-2（`partRepair`）・B-3（`partDepth`）・C は未実装だった（B-2 は下記、B-3 以降は次の段階）。本物のモデルでの `infer_real.py` は B の終わり（B-3 後）に実行する。Windows 実機・Windows CI（push なし）、Mac 画面での目視、Xcode アプリのビルド/テスト、Intel Mac は今回確認していない。

### B-2: `partRepair`

- Rust: `castor-infer/src/part_repair.rs` に Swift `PartBacking.swift`（14d2755）の `straightRGBA` と `repaired` を移植した。前乗算 RGBA8 から straight への整数変換（`(v*255 + a/2)/a`）、被写体マスクの 0〜1 clamp と `Float(a) * m` の `rounded()`、repair mask の `>= 128` 判定、`PartCanvasMapping.canvasPoint` の `Double` 座標計算、backing レイヤーの双線形サンプル（dy→dx の順、`w > 0` のスキップ、f32 の積み上げ順はそのまま）、`alpha > 0.5`、`min(max(color/alpha*255 + 0.5, 0), 255)` の丸めを同じ順で行う。入力画像・レイヤーは写さず読み、出力は呼び出し元の配列へ直接書く。マスクの NaN・無限大は Swift の `UInt8(...)` のように落ちずに失敗を返す。canvas 座標の checked 演算は書き込み前に調べ、途中で失敗しない。
- Swift: `PartBacking+Rust.swift` に `rustStraightRGBA` / `rustRepaired` / `rustRepairBacking` を置き、`PartBacking.swift` の `repairBacking` が `backend.runsRust(.partRepair)` のとき Rust の straight → 通常の `decompose`（`partDecompose` 自身のモジュール選択で Rust か Swift）→ Rust の repaired の順に実行する。`partDecompose` だけオフでも `decompose` が Swift で走って `partRepair` は動く（`segmentation,faceDetect,partRepair` の 20 シードで `SAME`、`partRepair: rust=20 fallback=0` を確認）。Rust の失敗（panic・上限・確保・NaN マスク・フック・FFI status）は `PartRustFailure` として `repairBacking` が捕まえ、`recordFallback(.partRepair)` を1回記録して `repairBacking` 全体を Swift（`straightRGBA`・`decomposeInSwift`・`repaired`）で最初からやり直す。途中までの Rust の結果は混ぜない。モデルの失敗・答えの大きさ違い・取り消し・不正画像はそのまま外へ出し、fallback しない。`partDecompose` の失敗は `decompose` 側が 1 回記録して Swift でやり直し、その後 `partRepair` は完成した Swift の部品で続ける。成功は `repairBacking` 1回につき `recordRust(.partRepair)` が1回（`partDecompose` は別に数える）。`decomposeInSwift` は internal にしただけで中身は変えていない。`straightRGBA` / `repaired` の Swift 実装はそのまま残した。
- C ABI: `castor_infer.h`（正本と写し）に `castor_infer_part_repair_straight` と `castor_infer_part_repair_repaired` を足した。どちらも状態を持たない純粋な関数で `castor_ffi!` の `catch_unwind` を通し、出力は呼び出し元の配列へ直接書く。repaired は `CastorInferPartMapping` と解決済み backing レイヤーのポインタ列（最大 `CASTOR_INFER_MAX_PARTS`）を借り、長さ・画像上限・マスク非有限・0 以下の mapping を書き込み前に拒否する。ハンドルを使う `partDecompose` の経路は従来どおり poison gate 付き。C ABI の形が変わったので ABI を 14 から 15 に上げ、ヘッダー・`castor_core_abi_version()`・Swift の照合テストを合わせた。
- テスト: Rust は `part_repair` 3 本（Swift 実装から作った straight の golden 2 種と repaired の golden、マスクサイズ違い、NaN/無限大マスク・長さ・上限で出力を変えない）、`castor-ffi` 2 本（straight/repaired の golden、サイズ・長さ・レイヤー・mapping・NaN の拒否で出力を変えない）。Swift は Arils に 7 本（`.swift`/`.rust` の `repairBacking` パリティ（マスクあり・なし・サイズ違い、深度入力）、Swift 分解 + Rust カーネル単体の一致、NaN マスク/壊れたレイヤー/0 mapping の Rust 失敗、モデル失敗、答えの大きさ違い、NaN 応答の decompose fallback、取り消し・不正画像、Debug フック 3 か所 0/1/2 と decompose フック、回数）、CastorDesktop に 3 本（固定種 20 回のパリティ、Debug/Release で動く失敗挙動、Debug フック・回数）を足した。固定種 20 回は小さい画像で約 8.8 秒。
- 有効化前 300 シード（`0 300 segmentation,faceDetect,partDecompose,partRepair`、Release `-DCASTOR_RUST_COMPARE`）: `faceDetect.face` 100 compared / 0 different、`faceDetect.networkInputs` 100 / 0、`partDecompose.studentInputs`・`tiles`・`layers`・`depthInput` 各 300 / 0、`partRepair` 300 / 0、`partDepth`・`partParallax.layers`・`partParallax.rig`・`segmentation.downsample`・`segmentation.probability` 各 300 / 0、`segmentation: rust=1800 fallback=0`、`faceDetect: rust=100 fallback=0`、`partDecompose: rust=300 fallback=0`、`partRepair: rust=300 fallback=0`、`SAME`（終了コード 0）。
- わざと入れた小さな間違い: 一時複製の `part_repair.rs` の repaired の赤チャンネル丸め `+ 0.5` を `+ 0.25` に変えてビルドすると、30 シード（`segmentation,faceDetect,partDecompose,partRepair`）で `partRepair` 30 different（`seeds [0, 1, 2, 3, 4, 5, 6, 7]`）・`partParallax.layers` 5 different、`DIFFERENT`（終了コード 1）。複製は削除済み。
- `partRepair` を `rustByDefault` に追加した（40 件中 38 件が既定オン）。承認済み一覧の 3 か所を同じ一覧に更新し、静的検査 26 本が通った。
- テスト件数（B-2 終了時）: Rust `cargo test --offline --workspace` 139 passed（ffi 37、format 37、gif 3、infer 21、motion 7、player 17、raster 7、rig 10）。Swift/Python の全件は B 終了ゲートで測る。
- 未確認（B-2 終了時点）: B-3（`partDepth`）・C は未実装だった（B-3 は下記、C は次の段階）。時間・メモリと本物のモデルでの比較は B 終了ゲートで測る。Windows 実機・Windows CI（push なし）、Mac 画面での目視、Xcode アプリのビルド/テスト、Intel Mac は今回確認していない。

### B-3: `partDepth`

- Rust: `castor-infer/src/part_depth.rs` に Swift `PartDepth.swift`（14d2755）の `PartDepthModel.estimate` の前後処理を移植した。`depth.json` の説明検査（format 1、高さ・幅 16〜2048、入力タグ・深度タグは空でなく各 1024 以下、重複なし、深度タグは入力タグの部分集合、`model`/`onnx` はファイル名のみ、`input`/`output` は空でない、`fallback` は深度タグと同数で有限かつ 0〜1、入力 `(4+inputTags)*H*W` と出力 `depthTags*H*W` は `2^28` 値以下）、モデル入力の構築（絵の 4 面をそのまま、続けて入力タグ順に `Float(alpha) / 255`）、答えの長さと全値有限の検査、深度面のコピー、部品ごとの平均（`alpha[i] > 127` の画素だけを順に f32 で足し、重みは `+1` ずつ。重み 0 の部品は Swift が解決した固定値 `fixed[tag] ?? default ?? unknownDepth`）、を同じ順で行う。`PartDepthFrame`、`canvasPlane`、`FixedPartDepth`、固定かモデルかの選択は Swift のまま。モデルは 1 回だけ動く。
- モデルの境目: 作業ハンドルで `begin`（説明・入力枚数・長さの検査）→ `write_input`（Rust がモデル入力 `[1, 4+inputTags, H, W]` を Swift の配列へ直接書く）→ Swift がモデルを 1 回動かす → `finish`（Rust が答えを検査し、深度面 `depthTags` 枚をそれぞれ別の呼び出し元配列へ直接書き、平均も直接書く。余分な連続バッファは作らない）。絵とアルファは `write_input`/`finish` の呼び出しの間だけ借り、Rust に保持しない。要求の model・input・output・shape は既存の `CastorInferWork` の取得関数で返す。
- 失敗: Rust の失敗（panic・上限・確保・NaN/無限大の入力または答え・答えの長さ違い・フック）は `PartRustFailure` として **`PartDepthModel.estimate` の中で**捕まえ、`recordFallback(.partDepth)` を1回記録して `estimate` 全体を Swift（元の実装を `estimateInSwift` として残したもの）で最初からやり直す。Rust のエラーを呼び出し元へ投げないので、`try?` で呼ぶ `PartParallax.parallax` などが黙って `FixedPartDepth` に切り替わることはない。モデルのエラーは今のエラーをそのまま外へ出し、fallback しない。答えの大きさ違い・出力欠けは Swift 側の既存 guard の `PartDepthError.unexpectedOutput("\(d.output) size")` をそのまま外へ出し、fallback しない。`noDepthInput` とフレーム違いの `incompatible` は Rust を呼ぶ前の既存 guard でそのまま返し、数えない。成功は `recordRust(.partDepth)` が1回（`FixedPartDepth` は Rust を呼ばない）。
- Swift: `PartDepth+Rust.swift` に `rustEstimate`、`PartDepth.swift` の `estimate` を振り分けに変更し、元の本文を `estimateInSwift` に移した（中身は変えていない）。`PartDepth.estimator` の選択、`PartDepthMap.depth` / `canvasPlane`、`PartDepthDescription.validate` / `checkCompatible`、`PartDepthFiles` は変えていない。`PartDepthModel(description:model:parts:backend:)` の `backend` を使って `partDepth` のモジュール選択に従う。
- C ABI: `castor_infer.h`（正本と写し）に `CastorInferDepthDescription` と `castor_infer_part_depth_begin` / `write_input` / `finish` を足し、`CastorInferWork` の要求取得（model・input・output・output_count・output_at・batch_count・shape）を `partDepth` の 1 モデル要求にも対応させた。ハンドルは `handle(...)` の poison gate 付きで、パニック後は destroy だけが動く。説明・長さ・有限性・上限は Rust でもう一度調べ、失敗時は出力を書かず状態も壊さない。C ABI の形が変わったので ABI を 15 から 16 に上げ、ヘッダー・`castor_core_abi_version()`・Swift の照合テストを合わせた。
- テスト: Rust は `part_depth` 4 本（説明の範囲・タグ・fallback・上限、入力構築と非有限入力で出力を変えない、答えのコピーと平均・127/128 の境目・fallback・NaN/無限大で出力を変えない、セッションの順序）と `castor-ffi` 2 本（フル handoff・要求・入力/答えの検証・平均・順序違い・poison、不正な説明と出力不変）。Swift は Arils に 4 本（`.swift`/`.rust` のパリティと入力ハッシュ・平均・面・`canvasPlane`、モデル失敗・大きさ違い・出力欠け・`noDepthInput`/フレーム違い、NaN/無限大応答と NaN 入力での fallback・全体やり直し（`nanAlways` は `.model` のまま NaN の結果を返す）、Debug フック 3 か所 0/1/2 と回数）、CastorDesktop に 3 本（固定種 20 回のパリティ、Debug/Release で動く失敗挙動、Debug フック・回数）を足した。
- 有効化前 300 シード（`0 300 segmentation,faceDetect,partDecompose,partRepair,partDepth`、Release `-DCASTOR_RUST_COMPARE`）: `faceDetect.face` 100 compared / 0 different、`faceDetect.networkInputs` 100 / 0、`partDecompose.studentInputs`・`tiles`・`layers`・`depthInput` 各 300 / 0、`partDepth` 300 / 0、`partRepair` 300 / 0、`partParallax.layers`・`partParallax.rig`・`segmentation.downsample`・`segmentation.probability` 各 300 / 0、`segmentation: rust=1800 fallback=0`、`faceDetect: rust=100 fallback=0`、`partDecompose: rust=300 fallback=0`、`partRepair: rust=300 fallback=0`、`partDepth: rust=454 fallback=0`、`SAME`（終了コード 0）。`partDepth` はモデルの種で直接の `estimate` と `parallax` 内の `estimate` の2回動く。
- わざと入れた小さな間違い: 一時複製の `part_depth.rs` のアルファ入力変換 `/ 255.0` を `/ 254.0` に変えてビルドすると、30 シード（5 モジュール）で `partDepth` 20 different（`seeds [1, 3, 4, 5, 7, 8, 9, 10]`、深度モデルを選んだ種のすべて）、`DIFFERENT`（終了コード 1）。複製は削除済み。
- `partDepth` を `rustByDefault` に追加した（40 件中 39 件が既定オン。残りは C の `partParallax` だけ）。承認済み一覧の 3 か所を同じ一覧に更新し、静的検査 26 本が通った。
- テスト件数（B-3 終了時）: Rust `cargo test --offline --workspace` 145 passed（ffi 39、format 37、gif 3、infer 25、motion 7、player 17、raster 7、rig 10）。Swift/Python の全件・時間・メモリ・本物のモデル・89/51 出力は次の B 終了ゲートで測る。
- 未確認: C（`partParallax`）は未実装。B 終了ゲートの項目は次節に記録する。Windows 実機・Windows CI（push なし）、Mac 画面での目視、Xcode アプリのビルド/テスト、Intel Mac は今回確認していない。

### B 終了ゲート（2026-12-28）

最終コード（B-3 のコミット）で実行した。一時フォルダー・ビルド用フォルダーはすべてリポジトリ外に置き、終了後に削除した。

1. 2,000 シード（`0 2000 segmentation,faceDetect,partDecompose,partRepair,partDepth`、Release `-DCASTOR_RUST_COMPARE`、`nice`、最大2並列）: 終了コード 0、`SAME`。

```
2000 seeds; armLeftParts 1705, armRightParts 1354, eyebrowParts 1664, face found 633, hairBackParts 1851, hairFrontParts 1887, head found 1827, hemParts 1842, neckwearParts 993, no face 34, no head 173, objectsParts 948, tailParts 976, wingsParts 1010
faceDetect.face                667 compared     0 different
faceDetect.networkInputs       667 compared     0 different
partDecompose.depthInput      2000 compared     0 different
partDecompose.layers          2000 compared     0 different
partDecompose.studentInputs   2000 compared     0 different
partDecompose.tiles           2000 compared     0 different
partDepth                     2000 compared     0 different
partParallax.layers           2000 compared     0 different
partParallax.rig              2000 compared     0 different
partRepair                    2000 compared     0 different
segmentation.downsample       2000 compared     0 different
segmentation.probability      2000 compared     0 different
  segmentation: rust=12000 fallback=0
  faceDetect: rust=667 fallback=0
  partDecompose: rust=2000 fallback=0
  partRepair: rust=2000 fallback=0
  partDepth: rust=2974 fallback=0
SAME
```

2. `time segmentation,faceDetect,partDecompose,partRepair,partDepth`（6 枚、本番サイズ、3 回交互の最小値、ネットワーク時間を除く、負荷平均 2.9）:

| 段階 | Swift ms | Rust ms | 差 |
|---|---:|---:|---:|
| `faceDetect` | 213.0 | 176.0 | -17.4% |
| `partDecompose` | 3284.0 | 1991.0 | -39.4% |
| `partDepth` | 11.0 | 11.0 | +0.0% |
| `partParallax` | 2327.0 | 2351.0 | +1.0% |
| `segmentation` | 78.0 | 75.0 | -3.8% |
| ピークメモリ | 974.6 MB | 916.4 MB | -6.0% |

全段階 +3% 以内（最大 +1.0%）、ピークメモリ +5% 以内。`partDepth` は最初の実装で +20.0%（10→12 ms）だったため、`finish` が深度面を別々の呼び出し元配列へ直接書く形にして余分な連続バッファの確保とコピーをなくし、+0.0% にした（ABI 16 の形はそのまま）。

3. `infer_real.py`（本物のモデル、Windows と同じ ONNX Runtime の道すじ、16 枚、作業フォルダーとモデルへのリンクは削除済み）: 終了コード 0、`SAME`。

```
16 pictures, 16 with See-through layers, 0 refused by Swift, 0 different
  segmentation: rust=8 fallback=0
  faceDetect: rust=16 fallback=0
  partDecompose: rust=16 fallback=0
  partRepair: rust=16 fallback=0
  partDepth: rust=16 fallback=0
SAME
```

4. フェーズ3までの出力:
- 89 出力: 通常 Release（`CASTOR_RUST_CORE=1`、`-DCASTOR_RUST_COMPARE` なし）の `pet-rig`・`pet-snapshot`・`arils-motion-eval` を保存済み `baseline-bin` の全オフと `rust-module-compare.py --jobs 5 --modules default --baseline-bin-dir <baseline-bin>` で比べ、`default: same; activity={}`、`report.json` の `default.status = "same"`・differences 0。
- 51 出力: `rust-migration-baseline.py --repeat 1 --label phase4b --bin-dir <通常 Release>` の 51 出力を保存済み `14d2755` の summary と比べ、`checked=51 mismatches=0 stable=True`。

5. テスト:

| 対象 | 結果 |
|---|---|
| Rust `cargo test --offline --workspace` | 145 passed（ffi 39、format 37、gif 3、infer 25、motion 7、player 17、raster 7、rig 10） |
| Arils Debug | `CASTOR_RUST_CORE=1` 455 passed（内訳 37+5+241+51+86+9+26）、`=0` 352 passed（37+3+177+30+75+6+24） |
| Arils Release（`-c release -Xswiftc -enable-testing`） | `=1` 419 passed（37+4+222+41+83+7+25）、`=0` 351 passed（37+3+177+30+75+6+23） |
| CastorDesktop Debug | `=1` 158 passed、`=0` 111 passed |
| CastorDesktop Release（`-Xswiftc -enable-testing`） | `=1` 148 passed、`=0` 111 passed |
| CastorCore Debug | `=1` 168 passed、`=0` 168 passed |
| Python 4 本 | 82 run / 77 passed / 5 skipped（core 26、distribution 40 中 5 skipped、bridge 6、windows neural 10） |
| Mac アプリ | Xcode Release（arm64、`CODE_SIGNING_ALLOWED=NO`）ビルド成功。`Castor.app/Contents/MacOS/Castor` は 20,857,896 bytes、`nm -gU` の `_castor_*` は 143 個で、`_castor_infer_part_repair_straight`・`_castor_infer_part_repair_repaired`・`_castor_infer_part_depth_begin`・`_castor_infer_part_depth_write_input`・`_castor_infer_part_depth_finish` を含む。配布時と同じ `strip -S -x` 後のコピーに `/Users/` のパスなし。`CastorTests` は `xcodebuild test -only-testing:CastorTests -resultBundlePath ...` の `xcrun xcresulttool get test-results summary` で 49 passed / 0 failed（`totalTestCount` 49）を確認した（UI テストは未実行）。 |

`CASTOR_RUST_CORE=1` の Arils・CastorDesktop 全ターゲットの Release ビルドも成功。Mac アプリの `@Test` は 49 件で、`CastorTests` だけを実行した（UI テストは未実行）。

6. 後片付け: 作業場所は clean。ステージ済みヘッダーと `libcastor_core.a` は ABI 16 の最終版。一時フォルダー・ビルド用フォルダー・`infer_real.py` の作業フォルダーとモデルへのリンクは削除済み。
- 未確認: C（`partParallax`）は未実装。Windows 実機・Windows CI（push なし）、Mac 画面での目視、Intel Mac は今回確認していない。

### C: `partParallax`

- Swift の順序修正（別コミット `cab08ea`）: `CanvasPlanes.removingPulled` が `tags: Set<String>` をそのまま回していたため、3つ以上の pulled 部品が重なる画素では起動ごとに足す順序が変わりうる状態だった。`PartParallax.pulledTags` の順に `filter` してから `compactMap` する形に直し、同じく `pulledTags` 順に処理する Rust と揃えた。これがフェーズ4で許された唯一の Swift の動きの変更で、79/51 出力・品質・テストが変わらないことは最終ゲートで確認する。
- Rust: `castor-infer/src/part_parallax.rs` に `PartParallax.swift` の `CanvasPlanes`（14d2755 + 上の順序修正）を移植した。`CanvasPlanes` の初期化（`hiddenColoursFromShown`、`boxBlur`（1/4 チャンネル）、`keepingMainRegions`、`maxFiltered`、`dilated`、`exposedLegs`、`nearShown`、`pulledVisible`/`pulledBehind`、深度の `canvasPlane`（`resampler::resample` bilinear）、4 グループの格子統計と fallback）、層の切り出し（`layer`、`pulledLayer`）、除去（`removingHair`、`limitingPulledVisibility`、`removingPulled`）、`depth`・`exposedLegCover` と、1 部品分の点をまとめて計算する `depthBatch`・`exposedLegCoverBatch` を持つ。`HeadRegionProfile` の所有権計算は `castor-rig` の `HeadProfile::ownership` をそのまま使い、写しを作っていない。`pulledTags` は `bottomwear, handwear, neckwear, wings, tail, objects` の固定順。`smin`/`smax`・標準の `sqrt`・FMA なし・同じ加算順を守り、画像・タグ・平面・点の寸法は checked 演算、canvas の面は `alloc_filled`/`alloc_values`（`try_reserve`）、参照表とタグ表は `reserve_exact`。新しい crate・外部 crate は足していない。
- canvas の作り方: `begin` で部品レイヤーのポインタ列（Swift の `parts.layers`）と深度データを借りて `CanvasPlanes` を1回だけ作り、`CastorInferWork` の `PartParallax` 状態に `apply` が終わるまで保持する。部品レイヤー（最大約100MB）は Swift から写さず、Rust が必要な隠れた色の面だけを内部で作る。`layer`/`pulledLayer` は結果を pending に1つだけ持ち、`output_info` で有無と矩形を調べ、`take_output` が同じ長さのときだけ写して解放する。`removingHair`/`removingPulled` はテクスチャと同じ大きさの呼び出し元配列へ直接書く。点の一括呼び出しは `depth` が一時配列に計算してから書くので途中の点で失敗しても出力を変えず、`exposedLegCover` も全点を計算してから写す。
- C ABI: `castor_infer.h`（正本と写し）に `CastorInferParallaxParts`・`CastorInferParallaxDepth`・`CastorInferParallaxFrame`・`CastorInferRect`・`CastorInferParallaxOwnership` と、`castor_infer_part_parallax_begin` / `layer` / `pulled_layer` / `output_info` / `take_output` / `removing_hair` / `removing_pulled` / `limiting_pulled_visibility` / `depth` / `exposed_leg_cover` を足した。全部 `castor_ffi!` と `handle(work)` の poison gate 付きで、パニック後は destroy だけが動く。`CASTOR_INFER_MAX_PARALLAX_POINTS=2^20` を追加。説明・層・深度・矩形・範囲・点・長さ・有限性は Rust でもう一度調べ、失敗時は出力を書かず状態も壊さない。C ABI の形が変わったので ABI を 16 から 17 に上げ、ヘッダー・`castor_core_abi_version()`・Swift の照合テストを合わせた。
- Swift: `PartParallax.swift` の `apply` は `applyInSwift`（元の `CanvasPlanes` をそのまま使うフォールバック）と Rust 経路に分かれ、`ParallaxCanvasOps` を挟んでリグ・レイヤー・揺れ・ピンの組み立て（`applyBody`、`addPulledClothes`、`gridMesh`、`pinch`、`swayGain`、`cellReach`、`opaqueRowBounds`、`centroidX`、最後の `PoseSweepValidator`）を共有する。`PartDecomposer.parallax` は自分の `backend` を渡す。`PartParallax+Rust.swift` の `RustParallaxCanvas` は `parts.layers` を借用して `begin` を1回呼び、ヘア層・除去・pulled 層・深度・露出脚・可視域制限を FFI で行う。`depth` は部品ごとに頂点列を1回、`exposedLegCover` は裾の頂点列を1回でまとめて呼ぶ。Rust の失敗（panic・上限・確保・NaN・shape 違い・フック）は `PartParallax.apply` の中だけで捕まえて `recordFallback(.partParallax)` を1回記録し、`apply` 全体を Swift で最初からやり直す（途中の結果を混ぜず、Rust のエラーを外へ出さない）。層が無い・小さすぎる髪/服（`nil`）やガードによる `nil` は失敗ではなく、`recordRust(.partParallax)` を1回記録する。既存の `CanvasPlanes` の Swift 実装はフォールバックとして残した。
- テスト: Rust `castor-infer` に 6 本（`hiddenColoursFromShown` の 0.95 境界の両側を専用テストで確認し Swift goldens の FNV ハッシュと画素 `[5,250,0,255]` を照合、`boxBlur` 1/4 チャンネルの Swift ビット goldens、`keepingMainRegions`/`maxFiltered`/`dilated`、上限・NaN・形状・pulled 順序）、`castor-ffi` に 2 本（begin → layer/pulledLayer → output_info/take_output、removingHair、タグ順を逆にした removingPulled の同一出力、limitingPulledVisibility、depth/exposedLegCover の有限出力と出力不変、深度フレーム付き canvasPlane、状態・上限・NaN・shape・poison）。Swift は Arils に 7 本（Debug では 8 本、`PartParallaxTests.hiddenColoursSkipBoundaryAt095IsExact` を含む）: `.swift`/`.rust` の Drawn パリティ（fixed/model 深度）、0.95 境界の両側パリティ、不正 shape・NaN・無限大・0 mapping の `rustApply` 失敗、NaN 深度での fallback 回数と一致、層なし・ガード nil の成功回数、Debug フックの最初・途中・最後（`after: 0, N/2, N-1`）と回数。CastorDesktop に 3 本（Debug では 3、Release では 2）: 固定種 20 回のパリティ（固定/モデル深度、リグ・スコア・全レイヤー・カバレッジ、20 回中 hair/hem/左右の腕/eyebrow が実際に追加されることを確認）、Debug と Release で動く NaN 深度の fallback 回数と一致、Debug フックと回数。固定種 20 回は約 16 秒（Debug）。
- 有効化前 300 シード（`0 300 segmentation,faceDetect,partDecompose,partRepair,partDepth,partParallax`、Release `-DCASTOR_RUST_COMPARE`）: 全12段階 300 compared / 0 different、`segmentation: rust=1800 fallback=0`、`faceDetect: rust=100 fallback=0`、`partDecompose: rust=300 fallback=0`、`partRepair: rust=300 fallback=0`、`partDepth: rust=454 fallback=0`、`partParallax: rust=300 fallback=0`、`SAME`（終了コード 0）。
- わざと入れた小さな間違い: 一時複製の `part_parallax.rs` の `removing_hair_into` の被写体アルファしきい値 `0.02` を `0.03` に変えてビルドすると、50 シードで `partParallax.layers` が 50 compared 中 41 different（`seeds [0, 1, 2, 3, 4, 5, 6, 7]`）、`DIFFERENT`（終了コード 1）で見つかった。別に `hiddenColoursFromShown` の `f < 0.95` を `f < 0.94` に変えると、専用 Rust テスト `hidden_colours_boundary_095_both_sides_match_swift` が FNV ハッシュ不一致で落ちた（infer_compare が見逃した境界を専用テストが捕まえることを確認）。複製は削除済み。
- `partParallax` を `rustByDefault` に追加した（40 件中 40 件が既定オン）。承認済み一覧の 3 か所と静的検査の一覧を同じ順に更新し、静的検査 26 本が通った。

### フェーズ4終了ゲート（2026-12-28）

最終コード（`3dc7951`、Swift の `removingPulled` 順序修正 `cab08ea` を含む）で実行した。一時フォルダー・ビルド用フォルダーはすべてリポジトリ外に置き、終了後に削除した。

1. 3,000 シード（`0 3000 segmentation,faceDetect,partDecompose,partRepair,partDepth,partParallax`、Release `-DCASTOR_RUST_COMPARE`、`nice`、最大2並列）: 終了コード 0、`SAME`。

```text
3000 seeds; armLeftParts 2558, armRightParts 2041, eyebrowParts 2496, face found 956, hairBackParts 2764, hairFrontParts 2833, head found 2741, hemParts 2751, neckwearParts 1471, no face 44, no head 259, objectsParts 1450, tailParts 1475, wingsParts 1511
faceDetect.face               1000 compared     0 different
faceDetect.networkInputs      1000 compared     0 different
partDecompose.depthInput      3000 compared     0 different
partDecompose.layers          3000 compared     0 different
partDecompose.studentInputs   3000 compared     0 different
partDecompose.tiles           3000 compared     0 different
partDepth                     3000 compared     0 different
partParallax.layers           3000 compared     0 different
partParallax.rig              3000 compared     0 different
partRepair                    3000 compared     0 different
segmentation.downsample       3000 compared     0 different
segmentation.probability      3000 compared     0 different
  segmentation: rust=18000 fallback=0
  faceDetect: rust=1000 fallback=0
  partDecompose: rust=3000 fallback=0
  partRepair: rust=3000 fallback=0
  partDepth: rust=4474 fallback=0
  partParallax: rust=3000 fallback=0
SAME
```

2. `time segmentation,faceDetect,partDecompose,partRepair,partDepth,partParallax`（6 枚、本番サイズ、3 回交互の最小値、ネットワーク時間を除く、負荷平均 4.2）:

| 段階 | Swift ms | Rust ms | 差 |
|---|---:|---:|---:|
| `faceDetect` | 215.0 | 179.0 | -16.7% |
| `partDecompose` | 3365.0 | 2047.0 | -39.2% |
| `partDepth` | 11.0 | 10.0 | -9.1% |
| `partParallax` | 2372.0 | 2100.0 | -11.5% |
| `segmentation` | 81.0 | 77.0 | -4.9% |
| ピークメモリ | 974.8 MB | 983.9 MB | +0.9% |

全段階 +3% 以内（最大 -4.9%、`partParallax` は -11.5%）、ピークメモリ +5% 以内。

3. `infer_real.py`（本物のモデル、Windows と同じ ONNX Runtime の道すじ、40 枚、作業フォルダーとモデルへのリンクは削除済み）: 終了コード 0、`SAME`。

```text
40 pictures, 38 with See-through layers, 2 refused by Swift, 0 different
  segmentation: rust=16 fallback=0
  faceDetect: rust=38 fallback=0
  partDecompose: rust=38 fallback=0
  partRepair: rust=38 fallback=0
  partDepth: rust=38 fallback=0
  partParallax: rust=38 fallback=0
SAME
```

4. フェーズ3までの出力:
- 89 出力: 通常 Release（`CASTOR_RUST_CORE=1`、`-DCASTOR_RUST_COMPARE` なし、今回の全40モジュール既定オン）の `pet-rig`・`pet-snapshot`・`arils-motion-eval` を保存済み `baseline-bin` の全オフと `rust-module-compare.py --jobs 5 --modules default --baseline-bin-dir <baseline-bin>` で比べ、`default: same; activity={}`、`report.json` の `default.status = "same"`・differences 0。
- 51 出力: 同ビルドで `rust-migration-baseline.py --repeat 1 --label phase4c --bin-dir <通常 Release>` を実行し、保存済み `14d2755` の summary と比べ、`checked=51 mismatches=0 stable=True`。Swift の `removingPulled` 順序修正後の出力も一致した。

5. テスト:

| 対象 | 結果 |
|---|---|
| Rust `cargo test --offline --workspace` | 153 passed（ffi 41、format 37、gif 3、infer 31、motion 7、player 17、raster 7、rig 10） |
| Arils Debug | `CASTOR_RUST_CORE=1` 463 passed（37+5+241+59+86+9+26）、`=0` 353 passed（37+3+177+31+75+6+24） |
| Arils Release（`-c release -Xswiftc -enable-testing`） | `=1` 425 passed（37+4+222+47+83+7+25）、`=0` 352 passed（37+3+177+31+75+6+23） |
| CastorDesktop Debug | `=1` 161 passed、`=0` 111 passed |
| CastorDesktop Release（`-Xswiftc -enable-testing`） | `=1` 150 passed、`=0` 111 passed |
| CastorCore Debug / Release | `=1` / `=0` とも 168 passed（Debug・Release 各） |
| Python 4 本 | 83 run / 78 passed / 5 skipped（core 27、distribution 40 中 5 skipped、bridge 6、windows neural 10） |
| Mac アプリ | Xcode Release（arm64、`CODE_SIGNING_ALLOWED=NO`）ビルド成功。`Castor.app/Contents/MacOS/Castor` は 21,036,952 bytes、`nm -gU` の `_castor_*` は 153 個（`_castor_infer_*` 48 個、新しい `_castor_infer_part_parallax_*` 10 個を含む）。配布時と同じ `strip -S -x` 後のコピーに `/Users/` のパスなし。`xcodebuild test -only-testing:CastorTests -resultBundlePath ...` の `xcrun xcresulttool get test-results summary` で 49 passed / 0 failed（`totalTestCount` 49）。B 終了ゲートと同じく `CastorTests` だけを実行し、UI テストは未実行 |

6. モジュール別の動作と zero-use:

| モジュール | 3,000 シード | 実画像 40 枚 | fallback | 実画像経路での zero-use |
|---|---:|---:|---:|---|
| `segmentation` | 18000 | 16 | 0 | なし |
| `faceDetect` | 1000 | 38 | 0 | なし |
| `partDecompose` | 3000 | 38 | 0 | なし |
| `partRepair` | 3000 | 38 | 0 | なし |
| `partDepth` | 4474 | 38 | 0 | なし |
| `partParallax` | 3000 | 38 | 0 | なし |

今回の 40 枚の `--see-through` 経路ではフェーズ4の6部品とも Rust が動き、zero-use は無い。2枚は Swift でもキャラクターを作れず同じように拒否された。モデル未導入時や See-through を使わない経路では `partDecompose` 以降は従来どおり動かない（機能の選択であり、fallback ではない）。既存の zero-use（`maskRefinement`、`silhouetteDepth`、`ribbonDepth`、`bindingDepth`、`pairColor`、`followingHair`）は変わらない。

7. 後片付け: 作業場所は clean。ステージ済みヘッダーと `libcastor_core.a` は ABI 17 の最終版。一時フォルダー・ビルド用フォルダー・`infer_real.py` の作業フォルダーとモデルへのリンク・派生データは削除済み。
- 未確認: Windows 実機・Windows CI（push なし）、Mac 画面での目視、Intel Mac は今回確認していない。Xcode アプリの UI テストは未実行。

### フェーズ4の直し（2026-12-28 追記）

- `ArilsPartInference/PartParallax+Rust.swift` の無条件 `import CoreGraphics` / `import simd` を削除した。Apple 専用モジュールの import を共有 Swift のソースと Desktop テストで検査し、`canImport` か `os(macOS)` / `os(Windows)` の外側の `#if` が無いものを断る静的検査を追加した（`test_apple_only_imports_are_conditionally_compiled`）。`0e2a566` ではこの2行だけを検出し、修正後は0件。
- `PartDecomposer+Rust.swift` で、幅・高さが0以下・RGBA 長の不一致は `invalidImage` のまま、65,535 超・`2^28` 画素超・かけ算のあふれは `PartRustFailure.failed` にして、`decompose` が `recordFallback(.partDecompose)` を1回記録して Swift で最初からやり直すようにした。66,000×40 のテスト `rustPartDecomposeOversizedImageFallsBackToSwift` を追加（Swift と同じ結果、rust=0 / fallback=1）。
- Mac アプリのテスト件数は 53 ではなく 49（ソースの `@Test` も 49）。`-resultBundlePath` と `xcrun xcresulttool get test-results summary` の `totalTestCount` で 49 passed / 0 failed を確認した。従来の「48」は画面の行を数えていたためで、1件足りなかった。
- 直し後のテスト件数: Rust `cargo test --offline --workspace` 153 passed、Arils Debug `=1` 463 / `=0` 353、Arils Release `=1` 425 / `=0` 352、CastorDesktop Debug `=1` 161 / `=0` 111、CastorDesktop Release `=1` 150 / `=0` 111、CastorCore 168、Python 83 run / 78 passed / 5 skipped（core 27）。追加の 100 シード（3000..<3100、全6部品）の `infer_compare.py` も `SAME`、全6部品 rust>0 / fallback=0。

## フェーズ5 準備（2026-12-29）

フェーズ5の A/B/C の部品のうち、A-1〜A-9 と B-1〜B-6 を実装・比較・既定オンにした（下の「フェーズ5 A-1〜A-4」「フェーズ5 A-5〜A-9」「フェーズ5 B-1」〜「フェーズ5 B 終了ゲート」と部品表）。C-1〜C-4 はまだ入れていない。ここには準備（1〜8）の記録も残す。

### 準備でやったこと

1. **Swift の不具合を2つ修正**（別コミット、それぞれテスト付き）
   - Codex の WebSocket 受信: `URLSessionWebSocketTask.maximumMessageSize` を 100,000,000 に設定
     （既定 1 MiB で 1,048,577 バイトの1通が切れ、`CodexGeneratedImage` の上限 90,000,000 文字と合わなかった）。
     1,048,600 バイトの1通を受け取るセッションテストを追加。
   - `DesktopInstaller.assembleFromInstalled`: 同じ内容のファイルが複数あるとき、再利用する元を
     パス名の昇順で最初の1つに固定（辞書の順番で起動ごとに変わっていた）。8組の重複ファイルの片方を壊し、
     パッチだけで更新できることを確かめるテストを追加。
2. **`CastorCore` に Rust をつないだ**: `Arils` に `ArilsCore` product を追加。`CastorCore/Package.swift` は
   `CastorDesktop` と同じ `CASTOR_RUST_CORE` 判定（`CASTOR_RUST_CORE=1/0`、未設定は
   `../Arils/Sources/CCastorCore/lib/` の静的ライブラリの有無）、`ArilsCore` と Rust 有効時だけ `CCastorCore` に依存、
   本体とテストの両方に `.define("CASTOR_RUST_CORE")`。CastorCore は既定 MainActor なので、Rust を呼ぶ
   純粋な文字列ヘルパー（`PetSpeechSegmenter`、`PetReaderLines`、`OllamaStreamingSentenceExtractor`、
    音声エネルギーの型）を `nonisolated` にした。`castor-core-check.yml` の対象に `Arils/**` と `CastorCoreRS/**` を追加。
   Linux でのビルドは未確認。macOS では Mac アプリの Debug テストと CastorCore テストを Rust あり/なしで確認。
3. **外部 crate を3つ追加**: `sha2 = "=0.10.9"`（`default-features = false`）と `flate2 = "=1.1.11"`
   （`default-features = false`, `features = ["rust_backend"]`）は `castor-install` だけ、
   `unicode-segmentation = "=1.14.0"` は `castor-conversation` だけ。推移依存の版も `Cargo.lock` に固定:
   block-buffer 0.10.4、cfg-if 1.0.5、cpufeatures 0.2.17、crypto-common 0.1.7、digest 0.10.7、
   generic-array 0.14.7、typenum 1.20.1、libc 0.2.191、version_check 0.9.5（ビルドのみ）、
   adler2 2.0.1、crc32fast 1.5.6、miniz_oxide 0.9.1、simd-adler32 0.3.10。`THIRD_PARTY_NOTICES.md` に
   全 crate の表示と MIT / Apache-2.0 / 0BSD / Zlib のライセンス全文を追加し、静的検査で版・配置・通知を確認。
4. **土台の crate と C ABI**: `castor-conversation` と `castor-install` を workspace に追加し、`castor-ffi` から依存。
   `CastorCoreRS/include/castor_conversation.h` と `castor_install.h` を追加して `castor_core.h` から読み込み、
   `Arils/Sources/CCastorCore/include` に同一コピーを置いた。ABI は 17 から **18** に上げ、
   ヘッダー・`castor_core_abi_version()`・Rust テスト・静的検査を合わせた。`CoreModule` に19件
   （`waveDecode`、`modelNames`、`feelingTokens`、`agentRouting`、`desktopPreferences`、`replyParse`、
   `sentenceStream`、`speechSegments`、`aiAlignment`、`packageCheck`、`zipExtract`、`installFlow`、
   `inAppRecords`、`installLayout`、`modelFiles`、`localChat`、`neuralSpeech`、`claudeBridge`、`codexServer`）を追加し、
   すべて `rustByDefault` の外に置いた（既定は40件のまま）。公開しているのは長さ検査と未使用ハンドル型だけで、
   部品のカーネルはまだ無い。
   - `castor-conversation` の上限: 通常の入力 4 MiB、`tokenizer.json` 64 MiB。`limits.rs` に checked 演算・
     `try_reserve` 補助・エラー種別。
   - `castor-install` の上限: アーカイブ 2 GiB、展開後合計 4 GiB、ZIP 項目 65,534、ファイル一覧 20,000、
     パス 1,024 バイト、Setup の依頼/状態ファイル 8,192 バイト、依頼の寿命 60 秒。`lock.rs` は
     Swift が `castor_install_lock` を持っている証拠（`lock_held == 1`）を必須にする型。
   - ハンドルは `CastorConversationHandle` / `CastorInstallHandle` と poison フラグだけを用意し、
     panic 後は解放以外を受け付けない（`castor_ffi!` の `handle(...)` 用）。
5. **共通 JSON 読み書き（`castor-format::json`）**: Apple の `JSONDecoder` / `JSONEncoder` に合わせた。
   この Mac で実測して決めたこと:
   - 同じキーは最初が勝つ。末尾の余分なコンマ（オブジェクト・配列）、先頭の UTF-8 BOM、ASCII 空白は受け付ける。
   - 拒否: `1e999` / `-1e999` / `1e-999` / `1e-400` など有限でない・0 に潰れる数、片方だけのサロゲート、
     文字列内の生の制御文字、`01`、`NaN`、`Infinity`、後ろの余分な文字、コメント、不正な UTF-8、二重 BOM。
   - 入れ子の深さ: この Mac の `JSONDecoder` は **512 が通り 513 が落ちる**（600 も落ちる）。
     `max_depth` は 512 コンテナに合わせた（指示書の「513は通り」より厳しい側ではなく、実測に一致）。
   - 整数の場所: `1.0` と `1e0` と `-0.0` は通し、`1.5`・`1.0000000000000002`・範囲外は断る（実測どおり）。
     整数トークンは i64/u64 に収まれば正確に保持し、それ以外は有限な f64 として保持する。
   - 知らないキーの範囲外の数: `JSONDecoder` は知らないキーの値を変換せず読み飛ばすため
     `{"a":1,"x":1e999}` を通した。共通リーダーはスキーマを知らずに読むので、**範囲外の数は知らないキーでも断る**
     （Swift より厳しい。拒否時は Swift の `JSONDecoder` に戻るので答えは変わらない）。有限な巨大整数
     （44桁）は f64 として受け、整数として読むときだけ断る。この差は doc コメントとテストに残した。
   - 書く側: キーは UTF-8/スカラー順、2スペースの pretty、`" : "`、空の配列/オブジェクトは
     改行を1つ挟む、`/` は `\/`、制御文字は短縮形か小文字 `\u00xx`、数は最短往復で
     `1e-4..1e16` の外は指数（`1e+16`、`1e-05`、`-0`）、`Date` は 2001-01-01 からの秒数（Double）。
     `requestMarkdown` のレイアウト JSON は Swift の `[.prettyPrinted, .sortedKeys]` とバイト一致する
     ゴールデンで確認。
   - C API には `castor_format_json_validate` を追加（将来の会話・設定・導入モジュールは Rust 側で
     `castor_format::json` を直接使う。`castor-conversation` / `castor-install` は `castor-format` に依存）。
6. **文字の表**: 渡された `make_text_tables.swift` で `LETTER` 766・`NUMBER` 235・`ALPHANUMERIC` 824・
   `TRIMMED` 10 の範囲表を生成し `castor-conversation/src/text_tables.rs`（約35KB）に置いた。
   `text.rs` は二分探索、最初のスカラーだけを見る分類、`unicode-segmentation`（`graphemes(true)`）、
   1文字ずつ `char::to_lowercase` を使う `swift_lowercased`（`ΟΣ` → `οσ`）を用意。
   Swift 側テスト（macOS のみ）は全 0x110000 スカラーで4表を `Character.isLetter` / `isNumber` /
   `CharacterSet.alphanumerics` / `whitespacesAndNewlines` と照合し、漢数字・U+3099・U+200B・正準等価
   （`==`/`contains`/`Set`/辞書キー）・σ・書記素の基準値を固定した。Rust 側にも表の境界・分類・σ・
   書記素（デーヴァナーガリーの差は許容）のテストを追加。`FeelingTokenizer` の未知文字の点数が
   「最小値−10」であることを、最小値そのものと結果が変わる合成語彙で確かめるテストを追加した
   （`min-10` なら `[あX]`、`min` なら `[あ, unk]`）。生成スクリプトはコミットしていない。
7. **`TalkCompare`**: 渡された5つの Swift ファイルを `CastorDesktop/Sources/TalkCompare` に置き、
   `CASTOR_RUST_CORE` 有効時だけ `talk-compare` product / target（依存は `PetRuntime`、`ArilsPortable`、
   `CastorCore`）を追加。配布ビルド・Xcode プロジェクト・CI に名前が入らないことを静的検査で固定し、
   Python / `fake_local.py` / `make_text_tables.swift` はコミットしていない。
   Release `-DCASTOR_RUST_COMPARE` ビルド成功。`phase5_compare.py --check-tool` の Swift だけの実行は
   text 10 シード（168 結果）・install 3 シード（28 結果）・local 2 シード（60 結果、偽サーバーは空きポート）で
   すべて `SAME`。`-DCASTOR_PHASE5_EXTRACT` は B-2 の `PackageZIP.extract` を作るまでコンパイルできない
   （指示書どおり、それまでは `ditto` の経路だけを使う）。
8. **わざと失敗させる仕組み**: `ArilsCore` に `RustPhase5TestHooks` と `rustPhase5ShouldFail(_:)` /
   `rustPhase5ShouldFailSend(_:stage:)` を追加（Debug のみ）。モジュールごと・スレッドごとの使い捨てで、
   `after:` で何回目の呼び出しで失敗させるかを選ぶ。C の通信向けに `.beforeSending` と `.afterSending` を
   別カウンタで用意した。Release では常に false。既存の `RustCoreActivity.recordRust` / `recordFallback` を
   使う前提で、静的検査は「19件が既定オフのまま」「`runsRust` を付けたら `recordFallback` も必要」を準備した
   （まだどの部品も `runsRust` にはつないでいない）。

### フェーズ5の部品（2026-12-29 A-1〜A-9 終了時）

| 部品 | 状態 |
|---|---|
| A-1 `waveDecode` | 実装済み・`rustByDefault` 有効。TalkCompare `text` 3000シード `SAME`（rust 1364、fallback 0）。わざと入れた24bitの桁ずらしは272件の違いで検出 |
| A-2 `modelNames` | 実装済み・`rustByDefault` 有効。TalkCompare `text` 3000シード `SAME`（rust 12000、fallback 0）。わざと入れた M の倍率変更は326件の違いで検出 |
| A-3 `feelingTokens` | 実装済み・`rustByDefault` 有効。TalkCompare `text` 3000シード `SAME`（rust 14456、fallback 0）。わざと入れた byte 名の16進小文字化は4649件の違いで検出。モデル本体は Swift のまま |
| A-4 `agentRouting` | 実装済み・`rustByDefault` 有効。TalkCompare `text` 3000シード `SAME`（rust 3000、fallback 0）。わざと入れた書記素境界チェック除去は2件の違いで検出 |
| A-5 `desktopPreferences` | 実装済み・`rustByDefault` 有効。TalkCompare `text` seeds 4000..<7000 `SAME`（rust 1491、fallback 0）。わざと書くキーを `naturalFaceMotion2` から変更は590件の違いで検出 |
| A-6 `replyParse` | 実装済み・`rustByDefault` 有効。TalkCompare `text` seeds 7000..<10000 `SAME`（rust 3000、fallback 0）。response の点数を100から50に変更は2件の違いで検出 |
| A-7 `sentenceStream` | 実装済み・`rustByDefault` 有効。TalkCompare `text` seeds 10000..<13000 `SAME`（rust 54086、fallback 0）。終わり `。` を外す変更は520件の違いで検出 |
| A-8 `speechSegments` | 実装済み・`rustByDefault` 有効。TalkCompare `text` seeds 13000..<16000 `SAME`（rust 30000、fallback 0）。読む行の上限22を21に変更は1件の違いで検出（専用テストでも確認） |
| A-9 `aiAlignment` | 実装済み・`rustByDefault` 有効。TalkCompare `text` seeds 16000..<19000 `SAME`（rust 4576、fallback 0）。説明の上限600を100に変更は1315件の違いで検出。600→599は30,000比較では出なかったが、599/600/601の専用境界テストで確認 |
| B-1 `packageCheck` | 実装済み・`rustByDefault` 有効。TalkCompare `install` seeds 0..<400 が `SAME`（rust 21995、fallback 0）。わざと入れた ZIP 名のバックスラッシュ検査除去は 2000 シードで 6 件の違いとして検出 |
| B-2 `zipExtract` | 実装済み・`rustByDefault` 有効。`PackageZIP.extract` を追加し、TalkCompare `install` は `-DCASTOR_PHASE5_EXTRACT` で使う。`packageCheck,zipExtract` 同時で seeds 0..<400 が `SAME`（zipExtract rust 798、fallback 0）。わざと入れた権限無視は 340/4,036 件の違いとして検出 |
| B-3 `installFlow` | 実装済み・`rustByDefault` 有効。TalkCompare `install` seeds 0..<400 が `SAME`（installFlow rust 909、fallback 0）。一時コピーから `PreviousInstall.json` の書き込みを外した間違いは 351/3,022 件の違いとして検出 |
| B-4 `inAppRecords` | 実装済み・`rustByDefault` 有効。TalkCompare `install` seeds 0..<400 が `SAME`（inAppRecords rust 6212、fallback 0）。一時コピーから `parentPID > 1` の確認を外した間違いは 70/3,022 件の違いとして検出 |
| B-5 `installLayout` | 実装済み・`rustByDefault` 有効。TalkCompare `install` seeds 0..<400 が `SAME`（installLayout rust 2284、fallback 0）。一時コピーで既存リンクを常に置き換え可にした間違いは 15/3,022 件の違いとして検出 |
| B-6 `modelFiles` | 実装済み・`rustByDefault` 有効。道具はこの部品を呼ばないため比較対象外。専用テストが parts/depth/feelings の 20 種類超の壊れた形と locate を確認し、一時コピーの `overlap*2 < tile` を `overlap*2 > tile` に緩めた間違いは専用 Rust テストで検出 |
| C-1 `localChat` | 実装済み・`rustByDefault` 有効。TalkCompare `local` seeds 0..<120 が `SAME`（rust 4550、fallback 0）。一時コピーで chunked の大きさを16進から10進に変えた間違いは 142/342 件の違いとして検出。HTTP/WebSocket 土台は Rust 単体テストで確認 |
| C-2 `neuralSpeech` | 実装済み・`rustByDefault` 有効。TalkCompare `local` seeds 0..<120 が `SAME`（rust 451、fallback 0）。一時コピーで HTTP の status を1つ下げる間違いは 29/342 件の違いとして検出（speech 8、speech status 10、speech preload 11） |
| C-3 `claudeBridge` | 実装済み・`rustByDefault` 有効。TalkCompare `local --modules claudeBridge` seeds 0..<120 が `SAME`（rust 1738、fallback 0）。一時コピーで待機中ステータスを `Waiting for approval...` に変えた間違いは 22/854 件の違いとして検出（seeds 0..<30） |
| C-4 `codexServer` | 実装済み・`rustByDefault` 有効。TalkCompare `local --modules codexServer` seeds 0..<120 が `SAME`（rust 4894、fallback 0）。一時コピーで待機中ステータスを `Waiting for approval...` に変えた間違いは 11/854 件の違いとして検出（seeds 0..<30） |

`rustByDefault` は **59件**（フェーズ4の40件＋フェーズ5の A-1〜A-9・B-1〜B-6・C-1〜C-4 の19件）。

### フェーズ5 A-1〜A-4（2026-12-29）

4部品とも、Rust の失敗・panic・上限超過・確保失敗は公開入口の中で1回だけ `recordFallback` して
Swift でやり直し、成功は1回だけ `recordRust` する。壊れた WAV や壊れた `tokenizer.json` のように
Swift も断る入力は、Rust の `MALFORMED` を受けて Swift の同じエラーを投げ、fallback に数えない。
Debug では `RustPhase5TestHooks.failNext(_:after:)` で何回目の受け渡しで失敗させるかを選べる。
`backend: CoreBackend = .automatic` を各入口に足し、既存の呼び出し（TalkCompare を含む）はそのまま動く。

- **A-1 `waveDecode`** (`castor-conversation/src/wave.rs`): RIFF/WAVE の PCM16/24/32 と IEEE Float32、
  extensible 形式を Swift と同じ検証・丸め・クランプで読む。会話の入力上限は 4 MiB なので、
  Swift の `WavePCM` が受ける 4 MiB 超 64 MiB 以下は Rust が `LIMIT` を返して1回 fallback する。
  C ABI は `castor_conversation_wave_decode`（結果 blob `CWAV` v1: u32 channels, u32 sample_rate,
  u64 sample_count, i16 samples）。既存の ABI は変えず追加のみのため ABI 18 のまま。
- **A-2 `modelNames`** (`castor-conversation/src/model_names.rs`): `NSRegularExpression` の ICU 挙動を
  手書きで再現。`(?i)` の `[a-z]` は A-Z・U+212A K・U+017F ſ を含む閉包、後読み・先読みも同じ集合、
  `\s` は U+3000 を含む25スカラー、数値は貪欲、最初のマッチが 0 以下・非有限なら後ろに別マッチが
  あっても nil。C ABI は `castor_conversation_model_scale`（`CMDL` v1: u32 found, u64 billions bits,
  u32 label_len, UTF-8 label）。Swift は `parameterSizeLabel(backend:)`・
  `parameterCountBillions(backend:)`・`isSmallModel(backend:)` と既存プロパティを用意。
- **A-3 `feelingTokens`** (`castor-conversation/src/feeling.rs`, `canonical.rs`, `canonical_tables.rs`,
  `space_tables.rs`): `tokenizer.json` を `castor-format::json` で読み、ハンドルに1回だけ載せる。
  語彙の同じ文字列は最初が勝ち（正準等価も含む）、Viterbi の同じ点数は `>` で先の経路を残し、
  未知文字は最小スコア−10、未知スパンは `<0xNN>` の UTF-8 バイトへ（全部あれば）落とす。
  Swift の `JSONSerialization` は文字列とキーの先頭 U+FEFF を1つ落とすため、共通リーダーの結果に
  同じ後処理をかける（実物の `tokenizer.json` に先頭 U+FEFF の語彙がある）。Swift の
  `replacingOccurrences(of: " ", with: "▁")` は次のスカラーが結合文字など Foundation が同梱と
  みなす2237スカラー（384範囲）のとき空白を置き換えないため、その表を生成して同じ規則にした。
  正準等価の辞書引き・部分一致のため Unicode 15.1.0 の NFD 分解2061件・合成クラス388範囲の表を持つ。
  C ABI は `castor_conversation_feeling_load`（ハンドルと `<s>`/`</s>` id）、
  `castor_conversation_feeling_piece_ids`、`castor_conversation_feeling_encode`（`CFTK` v1: u64 count,
  i32 ids）、`castor_conversation_handle_free`。ハンドルは panic で poison され、以後は解放のみ。
  Swift は Rust 成功時も元データを遅延用に持ち、segmentation/encode が失敗した時だけ1回 fallback で
  Swift 実装を組み立てる。`FeelingTokenizer(tokenizerJSON:backend:)`。モデルの実行は Swift のまま。
- **A-4 `agentRouting`** (`castor-conversation/src/agent_routing.rs`): Swift の per-scalar 小文字化、
  日本語の合図は正準等価な部分一致（書記素クラスタ境界に揃える）、英語は Swift `Character` 単位
  （`unicode-segmentation` の拡張書記素）で分割し、生成表の最初のスカラーで文字/数を判定する。
  C ABI は `castor_conversation_agent_routing`（`CAGT` v1: u32 flag）。Swift 入口は
  `CastorAgentPreferences.promptNeedsExternalAgent(_:backend:)`。

結果 blob はすべて Rust が確保し、成功時だけ `out_blob`/`out_length` に書いて
`castor_conversation_result_free(blob, blob_length)` で解放する。失敗時は出力に触らない。
C ABI の追加だけで既存の形は変えていないため、ABI は **18 のまま**。

### テスト件数（A-1〜A-9 終了時、2026-12-29）

| 対象 | 結果 |
|---|---|
| Rust `cargo test --offline --workspace` | 244 passed（ffi 53、format 52、conversation 62、install 2、gif 3、infer 31、motion 7、player 17、raster 7、rig 10） |
| CastorCore Debug | `=0` 172 passed、`=1` 201 passed（macOS の全スカラー表テストを含む） |
| CastorCore Release | `=1` 194 passed（Debug 専用フックテストを除く） |
| Arils Debug | `=0` 357 passed、`=1` 467 passed |
| Arils Release | `=1` 426 passed（Debug 専用フックテストを除く） |
| CastorDesktop Debug | `=0` 117 passed、`=1` 171 passed |
| CastorDesktop Release | `=1` 158 passed |
| Python 4 本 | 88 run / 83 passed / 5 skipped（core 32、distribution 40 中 5 skipped、bridge 6、windows neural 10） |
| Mac アプリ | Xcode Release（arm64、`CODE_SIGNING_ALLOWED=NO`、Rust あり）ビルド成功。`Castor.app/Contents/MacOS/Castor` は 23,538,840 bytes、`nm -gU` の `_castor_*` は 181 個で、新しい `_castor_conversation_*` を含む。配布時と同じ `strip -S -x` 後のコピーに `/Users/` のパスなし。Xcode Debug `CastorTests` のみ（UI テストなし、Rust あり）を `xcresulttool` で 49 passed / 0 failed（`totalTestCount` 49） |
| TalkCompare | Release `-DCASTOR_RUST_COMPARE` 成功。部品ごとの3,000シードと A 終了ゲートの30,000シードは下記のとおりすべて `SAME`、fallback 0 |

大きさ（Release arm64、`swift build -c release` / Xcode Release、Rust あり、変更前 a9af29a と同じ方法で計測）:

| 実行ファイル | 変更前 | 変更後 | 差 |
|---|---:|---:|---:|
| `CastorNeuralTTS` | 2,505,680 bytes | 3,113,408 bytes | +607,728 bytes（約 +0.58 MiB、1MB 未満） |
| `CastorAgentLauncher`（arm64 スライス） | 2,268,688 bytes | 5,235,152 bytes | **+2,966,464 bytes（約 +2.83 MiB、1MB 超）** |

`CastorAgentLauncher` の増加は 1MB を超えたので報告する。変更前は `CastorCore` が `Arils` に依存していなかったため
Rust が1つも入っていなかった。変更後は指示どおり `CastorCore` が `ArilsCore` と `CCastorCore` に依存し、
Xcode のリンクで Rust 静的ライブラリのオブジェクトが残る（`nm -gU` の `castor_*` は 542、`__TEXT` が約 +1.97MB）。
`CastorNeuralTTS` は 1MB 未満（`castor_*` 3個）で、どちらも動作は確認していない（起動・画面は未確認）。

### フェーズ5 A-5〜A-9 と A 終了ゲート（2026-12-29）

A-5〜A-9 も A-1〜A-4 と同じく、Rust の失敗・panic・上限超過・確保失敗は公開入口の中で1回だけ
`recordFallback` して Swift で最初からやり直し、成功は1回だけ `recordRust` する。Swift も断る入力
（壊れた設定・範囲外・不正な応答など）は Rust が結果または `MALFORMED` を返し、Swift と同じエラーを
投げて fallback に数えない。Debug では `RustPhase5TestHooks.failNext(_:after:)` で失敗させる。ABI は
追加のみで既存の形を変えていないため **18 のまま**（`castor_conversation.h` の関数と blob を追加）。

- **A-5 `desktopPreferences`** (`castor-conversation/src/desktop_preferences.rs`): 共通 JSON リーダーで
  `DesktopPreferences` の `decodeIfPresent` と同じく null・欠落を Swift の既定に任せ、明示された項目だけを
  正規化した名前順 JSON にする。`naturalFaceMotion2` のキーは変えない。範囲（`scale` 0.5...3、
  `petOpacity` 0.2...1、`neuralSpeed` 0.5...2）と URL（LM Studio/Ollama/Neural は loopback、Codex は ws/wss、
  Claude は http/https の loopback と `/` まで）を Swift と同じく調べ、性格 8,000・指示 4,000・モデル 1,024・
  声 256・言語 32 はすべて Swift Character で数える。C ABI は `castor_conversation_preferences_read` と
  `_write`（`CPRF` v1: u32 json_length + UTF-8 JSON）。Swift は `DesktopPreferenceStore.load(backend:)` /
  `save(_:backend:)` で、`PreferenceHistory/` への退避と `atomic` 書き込みは従来どおり Swift が行う。
- **A-6 `replyParse`** (`castor-conversation/src/reply_parse.rs`): 最初に全体を JSON として読み、だめなら
  Swift `Character` 単位で `{`..`}` の候補を順に試す。点数は response 100・message 90・motion_state 10・
  tts 5 で、同じ点数は先の候補を残す（`>`）。`tts` の中は項目ごとに読むので壊れた項目があっても他は残り、
  `tts` の外の形が違えばその JSON 全体を捨てる。`trimmingCharacters`・小文字化・clamp は Swift の
  min/max（-0.0 と 0.0 の順序を含む）に合わせる。C ABI は `castor_conversation_reply_parse`（`CRPY` v1:
  motion, emotion, intensity bits, speaking_rate bits, note_present, text/note 長と UTF-8）。数値の厳しさで
  `MALFORMED` のときは Swift の decoder に戻し、fallback に数えない。
- **A-7 `sentenceStream`** (`castor-conversation/src/sentence_stream.rs`): 途中の状態を 1 つの
  `CastorConversationHandle`（`castor_conversation_sentence_stream_create/append/flush`、panic で poison）に持つ。
  `.` `!` `?` `。` `！` `？`、閉じ記号の取り込み、数字の後・バッファ末尾の `.` を保留する規則、
  `Character.isLetter/isNumber` と `trimmingCharacters` は Swift と同じ。blob は `CSST` v1（件数・残り長・
  各文の長さ+UTF-8・残りテキスト）と `CSFL` v1（present・長さ・残り）。Swift は受け取った差分と flush の列を
  保持し、Rust 失敗時は最初から Swift で流し直して、既に返した文の数だけ飛ばす。最初・途中・最後・flush の
  失敗で重複も欠落も無いことをテストした。
- **A-8 `speechSegments`** (`castor-conversation/src/speech_segments.rs`): 文字数はすべて Swift Character
  （14/18、16/22、400）。改行・空白の正規化、文の分割、長い文の自然な区切り（優先記号・空白・日本語の
  助詞）、最初の1回だけの短縮、`neuralJoin` と 400 文字の結合を移植した。Swift の `Set<Character>` は
  正準等価なので U+037E（`;` と同じ）や分解された が/で も区切りとして扱い、
  `CharacterSet(charactersIn: "…")` は範囲ではなく文字列の文字そのもの（`-` を含む）だけを含む癖も再現した。
  C ABI は `castor_conversation_speech_segments` / `_spoken` / `_neural` / `_neural_join` /
  `reader_layout` / `reader_current_line`（`CSEG`・`CSJN`・`CLAY` v1）。Swift の `PetSpeechSegmenter` と
  `PetReaderLines` の各入口に `backend:` を足した。
- **A-9 `aiAlignment`** (`castor-conversation/src/ai_alignment.rs`): 応答は 65,536 バイトまで（超えたら
  `invalidResponse`、4 MiB 超は Rust の上限で fallback）。空白で trim した全体を最初の候補にし、続けて
  `{`..`}` の候補を読み、最初に形が合った JSON だけを使う。操作名、正規化値の 0...1・幅高さ>0・
  1.000001 の許容、画像内・2 画素以上の枠、頭の中（半開区間）に目と口の中心、目の左右、口が目より下、
  説明は trim 後 600 Character、を Swift と同じ順で調べる。`requestMarkdown` はテンプレート・
  `[.prettyPrinted, .sortedKeys]` の JSON・Swift の Float 表記まで Rust で作る。C ABI は
  `castor_conversation_ai_alignment_parse` / `_validate` / `_request`（`CAIA`・`CAIV`・`CAIM` v1）。
  Swift の `ArilsAIAdjustmentParser.parse/validate/requestMarkdown` に `backend:` を足した。

#### A 終了ゲートの結果

- `phase5_compare.py text --first 50000 --seeds 30000`（9部品すべて、529,996 結果）: `SAME`、全 fallback 0。
  rust 回数は waveDecode 13782、modelNames 120000、feelingTokens 144067、agentRouting 30000、
  desktopPreferences 14323、replyParse 30000、sentenceStream 544806、speechSegments 300000、aiAlignment 45506。
- 89 出力比較: 通常 Release（`CASTOR_RUST_CORE=1`、既定49部品、`-DCASTOR_RUST_COMPARE` なし）の
  `pet-rig`・`pet-snapshot`・`arils-motion-eval` を保存済み `baseline-bin` の全オフと
  `rust-module-compare.py --jobs 2 --modules default --baseline-bin-dir <baseline-bin>` で比較し、
  `default: same; activity={}`、`report.json` の `differences = []`。
- Mac アプリの Debug `CastorTests` は Rust ありで 49 passed / 0 failed（UI テストは未実行）、
  Release（arm64、Rust あり）ビルド成功（上表）。

### フェーズ5 B-1 packageCheck（2026-12-29）

`packageCheck` は `castor-install` の `hash.rs`・`version.rs`・`archive.rs`・`package.rs` と
`castor-ffi/src/install.rs` で実装し、`PackageIntegrity.sha256`（データ・ファイル）、
`PackageZIP.validate`、`DesktopDownloadManifest.package(platform:release:component:backend:)`、
`InAppSetup.isNewer`・`displayName` に `backend: CoreBackend = .automatic` を足した。

- **SHA-256**: `sha2` でデータとファイル（64 KiB の固定バッファで少しずつ読む）を計算し、小文字16進64文字を返す。
  ファイルが開けない・読めないときは `CASTOR_INSTALL_INVALID` を返し、Swift が同じファイルを開き直して
  元のエラーを投げる（fallback に数えない）。2 GiB を超えるデータは Rust の上限で fallback 1回。
- **版の比較**: Swift の `isNewer`・`displayName` の ASCII 部分（`v` の1回だけの除去、数字と `.` の先頭、
  空の節・Int64 あふれは nil、1文字の小文字だけを revision とみなす、HTTP の版と同じ比較）をそのまま移した。
  ASCII 以外を含む文字列は `Character` の書記素分割が castor-install の許可済み crate だけでは
  Swift と一致しないため `CASTOR_INSTALL_DELEGATE` を返し、Swift 実装を数えずに使う
  （すべてのマニフェスト版は ASCII 検証済みなので実運用の版は Rust が扱う）。
- **ZIP 検査**: `PackageZIP.validate` の規則をそのまま移した。EOCD の位置・コメント長・ディスク番号・
  項目数（1〜65,534）、Zip64 の印（0xFFFFFFFF）、暗号化フラグ、method 0/8、ローカルヘッダの署名・
  flags・method・名前一致・データ境界・`local+30 < 中央ディレクトリ開始`、名前（非空・先頭 `/` なし・
  `\` と `:` なし・制御文字なし・空/`.`/`..` の節なし）、大文字小文字を無視した重複、シンボリックリンク
  （0xA000）、宣言合計 4 GiB 以下、Windows の予約名（CON/PRN/AUX/NUL/COM1〜9/LPT1〜9）・末尾の `.`/空白・
  `<>"|?*`、プラットフォームとコンポーネントの許可一覧。**名前（中央・ローカルのどちらか）に 0x80 以上の
  バイトが1つでもあれば ZIP 全体を `CASTOR_INSTALL_DELEGATE` で Swift に任せ、fallback に数えない。**
  形式不正は `CASTOR_INSTALL_INVALID` を返し、Swift は既存の `PackageZIP.ZIPError.invalid` を投げる
  （fallback に数えない）。上限超過・確保失敗・panic は fallback 1回で Swift の実装をやり直す。
- **配布情報と住所**: `DesktopDownloadManifest.package(platform:release:component:)` の guard を同じ順序で移した。
  `schema == 1`、版と Release タグの一致、`^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$`、draft/prerelease でない、
  パッケージの存在、小文字16進64文字の SHA-256、`0 < bytes < 2,147,483,648`、ホスト付き URL は
  SeeThrough だけ・`CastorSeeThrough-<validVersion>-<platform>.zip`、固定リポジトリ
  `/Takenoko12345678/i-See-through/resolve/<40桁小文字16進>/castor/<asset>`、通常は Release URL の
  `https://github.com/Methurcoder/Castor/releases/download/<tag>/<asset>`（重複なし・サイズ一致）。
  URL は Foundation の `URL(string:)` と `url.path` のパーセントデコードに合わせ、scheme/host の大文字小文字を
  区別し、user/password/port/query/fragment を禁止し（空の `:` ポートだけは nil と同じ）、ホストの
  `%HH` デコードと、パス中の `%2e` 等のデコード後比較を行う。Swift へは `CPKG` v1 の詰めた要求
  （最大 8 MiB、Release asset 最大 65,536 件）を渡す。C ABI は
  `castor_install_sha256_data`・`castor_install_sha256_file`・`castor_install_zip_validate`・
  `castor_install_package_check`・`castor_install_version_newer`・`castor_install_version_display_name`・
  `castor_install_result_free` を追加し、ABI を **18 から 19** に上げた（結果 blob は `CSHA`/`CVSN` v1）。
- **状態コード**: 0 成功、4 入力拒否（Swift は従来のエラーを投げ fallback 0）、5 上限、6 Swift に任せる
  （fallback 0）、1/2/3 は引数・状態・内部/確保失敗（Swift は fallback 1回）。Debug では
  `RustPhase5TestHooks.failNext(.packageCheck)` が各入口で1回だけ失敗させ、Swift でやり直す。
- **上限**: `castor-install` の既存上限（アーカイブ 2 GiB、展開合計 4 GiB、項目 65,534）に加え、
  C ABI の package 要求 8 MiB、Release asset 65,536 件、版文字列 1 MiB。どれも超過は Rust の失敗として
  fallback 1回にし、答えは Swift 側で同じになる。

#### B-1 の確認結果

- `phase5_compare.py install --modules packageCheck`（seeds 0..<400、4,036 結果）:
  `SAME`、`packageCheck: rust 21995, fallback 0`。
- わざと入れた間違い: 一時コピーの `archive.rs` から `name.contains(&b'\\')` を外したところ、
  `install --modules packageCheck --seeds 2000` で 6/20,049 件の違い（`ZIP check` 1件と install step 5件）として
  検出された。確認後に一時コピーと差し替えたライブラリを削除し、元のライブラリで `SAME` を再確認した。
- テスト: Rust `cargo test --offline --workspace` 253 passed（install 10、ffi 54 ほか）。
  CastorDesktop Debug `=1` 177 passed、`=0` 121 passed、Release `=1` の `Phase5PackageCheck` 5 passed
  （Debug 専用フックテストを除く）。静的検査 32 passed。
- 注意: `install` 比較を並列で走らせると、Swift どうし（`--check-tool`）でも `DesktopInstaller.fetch` の
  `Task.detached` による最初の `.downloading` 通知が失敗直後に届くかどうかで 4,036 件中 0〜2 件ほど
  揺れることがある（`failed 0` 等の即時失敗の場面）。この揺れはモジュールとは無関係で、単独シードの
  再実行では一致する。B-1 の比較は揺れのない実行で `SAME` を確認した。

### フェーズ5 B-2 zipExtract（2026-12-29）

`PackageZIP.extract(_ archive: URL, to folder: URL, fallback: @Sendable (URL, URL) async throws -> Void) async throws`
を追加し、内部にテスト用の `backend:` 付き入口を置いた。`-Xswiftc -DCASTOR_PHASE5_EXTRACT` を付けると
`TalkCompare` の `extract` クロージャがこの関数を使い、付けないときは従来どおり `ditto` を使う。

- **Rust カーネル** (`castor-install/src/zip.rs`): EOCD の末尾最大 65,557 バイトを読み、`scan_zip` で全項目の
  名前・型・境界・重複・4 GiB 合計を先に検査する。中央・ローカルのどちらかの名前に 0x80 以上のバイトがあれば
  ZIP 全体を `CASTOR_INSTALL_DELEGATE` で Swift に渡し、書き込みも宛先作成もしない。それ以外は
  64 KiB のバッファと `flate2` の `DeflateDecoder` で method 0（stored）と 8（raw deflate）を少しずつ展開し、
  ZIP 全体も1項目もメモリに載せない。宣言した非圧縮サイズを予算とし、超えた瞬間に止める。終了時に
  非圧縮サイズと CRC-32 が一致しなければ失敗。通常ファイルとディレクトリだけを作り、シンボリックリンク・
  FIFO・ソケット等、通常ファイルに `/` が付いた名前、データを持つディレクトリ、格納項目のサイズ不一致は
  書き込み前に断る。宛先は存在しない（Rust が作り、失敗時に消す）か、空の実ディレクトリ（シンボリック
  リンク・ファイル・中身のあるフォルダーは `CASTOR_INSTALL_INVALID_STATE`、fallback を呼ばない）だけ。
  ファイルは `create_new` で作り既存ファイルを上書きしない。親ディレクトリは `create_dir` で必要時に作り、
  既存が実ディレクトリでなければ失敗する。
- **権限・後片付け**: 通常ファイル／ディレクトリの種別と下9ビットが記録されていて下9ビットが 0 でない
  ときだけ、その下9ビット（setuid・setgid・sticky は落とす）を設定する。記録がない・0 のときは ditto と
  同じくファイル 0644、ディレクトリ 0755。明示ディレクトリの権限は全ファイルを書いた後に深い方から
  適用する（読み取り専用ディレクトリの中にも書けるように）。作成したパスはすべて `CleanupGuard` に
  記録し、通常のエラーでも unwind 中の panic でも逆順に削除し、Rust が作った宛先フォルダーも削除する。
  読み取り専用にしたディレクトリは削除前に 0700 へ戻す。
- **Swift の失敗規則**: 成功は `recordRust(.zipExtract)` 1回。Rust 側の失敗（panic/上限/確保失敗、
  引数・内部/確保失敗・上限の 1/3/5）は Rust が書いた分を消した後 `recordFallback(.zipExtract)` を1回
  記録して `fallback(archive, folder)` を呼ぶ（ditto / PowerShell）。非 ASCII 名（`DELEGATE`）と壊れた
  ZIP・CRC/サイズ不一致・読めないアーカイブ（`INVALID`）は書き残しを消した後 `fallback` を呼ぶが、
  fallback には数えない。`fallback` が投げたエラーはそのまま外へ投げる。宛先が空でない・リンク・
  ファイルのときは `PackageZIP.ZIPError.invalid` を投げ、`fallback` を呼ばない（既存ファイルを守る）。
  取り消しは入口と fallback 直前で調べ、`CancellationError` を投げて fallback も記録も増やさない
  （Rust 実行中の取り消しは B-3 で扱う）。Rust 呼び出しは同期で、既存の Windows 展開と同じく
  呼び出し元の async コンテキストを展開中ブロックする。Debug では
  `RustPhase5TestHooks.failNext(.zipExtract)` が1回だけ失敗させる。
- **C ABI**: `castor_install_zip_extract(archive_path, archive_path_length, destination_path,
  destination_path_length)` を追加し、ABI を **19 から 20** に上げた。`zipExtract` は
  `packageCheck` を通った ZIP だけに使う前提で、許容一覧（プラットフォーム・コンポーネント）は
  `packageCheck` が担当する。Windows で動かすときは `scan_zip` が Windows 予約名も再確認する。
- **上限**: アーカイブ 2 GiB、展開合計 4 GiB、項目 65,534、EOCD 末尾 65,557 バイト、コピー用 64 KiB。

#### B-2 の確認結果

- `phase5_compare.py install --modules packageCheck,zipExtract`（`-DCASTOR_PHASE5_EXTRACT` 付き TalkCompare、
  seeds 0..<400、4,036 結果）: `SAME`、`packageCheck: rust 21995, fallback 0`、
  `zipExtract: rust 798, fallback 0`。この実行は非 ASCII 名の ZIP を `DELEGATE` で Swift（ditto）に渡し、
  ASCII のパッケージは Rust の展開で、ファイル内容と権限が ditto と一致した。
- わざと入れた間違い: 一時コピーの `zip.rs` の `file_mode` が権限を無視して常に 0644 を返すように変えたところ、
  同じ比較で **340 / 4,036 件の違い**（install step 0〜6）として検出された。確認後に一時コピーと差し替えた
  ライブラリを削除し、元のライブラリで `SAME` を再確認した。
- テスト: Rust `cargo test --offline --workspace` 261 passed（install 17、ffi 55 ほか）。
  CastorDesktop Debug `=1` 183 passed、`=0` 122 passed、Release `=1` 168 passed。Arils の
  `CoreBackendTests` は `=1` 5 passed、`=0` 4 passed。静的検査 `test_castor_core_rs.py` 32 passed。
  B-2 の Swift テストは ditto との内容・権限比較、traversal/absolute/backslash/case 重複/非 ASCII
  委譲/シンボリックリンク/CRC 不一致（予約名は windows の packageCheck 規則を検証）/サイズ超過・不足/切り詰め/圧縮方式/権限ビット/失敗時後片付け/
  fallback 呼び出し/上書き禁止/シンボリックリンク先の保護、カウント、Debug フック、一時ルートへの
  実インストールを含む。Rust テストは同じ境界を直接検査する。
- 注意: `install` 比較の並列実行では、Swift どうしでも `DesktopInstaller.fetch` の `Task.detached` による
  初回 `.downloading` 通知の到着がぶれて 4,036 件中 0〜2 件の差が出ることがある（既存のタイミング揺れで、
  `--check-tool` でも再現する）。単独シードでは一致し、上の `SAME` は揺れのない実行のもの。`SAME` を
  再確認する前に `swift test -c release` を走らせると `.build/release/talk-compare` が
  `CASTOR_RUST_COMPARE` なしに作り直されるため、比較の前にフラグ付きで `talk-compare` を再ビルドする。

### フェーズ5 B-3 installFlow（2026-12-29）

`DesktopInstaller.install`・`pruneOldVersions`・`uninstall` を Rust の
`castor-install/src/install_flow.rs`（`fsutil.rs`・`record.rs`・`json_support.rs` を含む）へ移した。
Swift は URLSession 相当のダウンロード、展開コールバック、stamp、進捗通知、ごみ箱コールバック、
取り消し確認だけを行い、Rust が次にすることを `CACT` v1 の行動 blob で答える。

- **C ABI**: `castor_install_handle_create` / `_free`、`castor_install_flow_install` /
  `_prune` / `_resume` / `_uninstall` を追加し、ABI を **20 から 21** に上げた。ハンドルは
  poison 付きで、panic 後は destroy だけが動き、破棄時に中断したステージを片付ける。変更系は
  `lock_held=1`（Swift が `castor_install_lock` を保持）を必須にし、0 は `CASTOR_INVALID_STATE`。
- **流れ**: リクエストは JSON（ルート、プラットフォーム、コンポーネント、repair、版、パッケージ、
  Release assets、解決済み URL）。Rust は stale stage/`.tmp-*` の掃除、選択の読み取り、
  既存フォルダの確認、`files.json` のダウンロード・検証（サイズ・SHA-256・`UpdateInventory.validate`
  と同じ範囲）、差分の組み立て（同じ内容のファイルは辞書順で最初の経路を再利用、足りない分だけ
  patch ZIP を取得・検証・展開）、失敗時の全 ZIP フォールバック、展開後の実行ファイル確認、
  指紋（SHA-256、最大 20,000 ファイル、シンボリックリンク拒否、`CastorInstall.json` とルートの
  `.DS_Store` を除外）、権限適用と実行可能確認、`CastorInstall.json` 書き込み、best-effort flush、
  一括 rename、`durableWrite`（一時ファイル + fsync + rename、親フォルダ flush）、
  `PreviousInstall.json`/`CurrentInstall.json` 更新と旧 `CurrentInstall.json` の片付け、
  `Downloads` の後片付けを行う。非 ASCII の ZIP 名は `ValidateZip` 行動で Swift の Unicode 検証を
  呼ぶ（fallback 回数は数えない）。
- **安全**: 新しい版が全部そろって検査を通るまで選択を変えない。移動前・移動後の取り消し確認
  行動があり、移動後は選択せずに `CancellationError` を返して新フォルダを次回の復旧に残す。
  ステージは drop ガードで必ず消し、選択の書き込みは `durableWrite` の順序を守る。削除は
  検証済みの選択中フォルダ（uninstall）と記録付きで内容が一致する古い版だけ（prune。Trash が
  残したフォルダは数えない）。ユーザーデータと Castor が作っていないファイルには触れない。
- **失敗の区別**: Swift はダウンロード・展開・stamp の結果を別々の番号（呼び出し側取り消し、
  `URLError.cancelled`、`downloadFailed(0)`、その他の `downloadFailed`、その他の `URLError`、
  その他のエラー）で返す。`downloadFailed(0)` は取り消しではなく元のエラーとして伝わる。
  取り消しは `CancellationError` をそのまま返し、fallback を数えない。破損 ZIP・マニフェスト不正・
  `missingApp`・`existing`・`busy` は Swift と同じ型のエラーで fallback 0。Rust 側の kernel 失敗
  （panic/上限/確保失敗/引数）は、選択がまだ変わっていなければ stage を片付けて fallback 1 回で
  Swift の入口を最初からやり直し、選択が新しい完全な版に変わっていれば再実行せずにその版を返して
  fallback 1 回だけ数える（後片付けは次回に回る）。Debug では
  `RustPhase5TestHooks.failNext(.installFlow, after:)` の 0 回目が入口前、1 回目が選択後に対応する。

#### B-3 の確認結果

- `phase5_compare.py install --modules installFlow --seeds 400`（`-DCASTOR_PHASE5_EXTRACT` 付き、
  4,036 結果）: `SAME`、`installFlow: rust 909, fallback 0`。
- わざと入れた間違い: 一時コピーの `install_flow.rs` から `PreviousInstall.json` の書き込みを
  外したところ、`--seeds 300` で 351/3,022 件の違い（install step 1〜6）として検出された。
  確認後に一時コピーと差し替えたライブラリを削除し、元のライブラリへ戻した。
- テスト: Rust `castor-install` 21 passed・`castor-ffi` 56 passed。Swift
  `Phase5InstallFlowTests` 8 件（両バックエンドの導入・差分・修復・掃除・削除、patch 順序と
  取り消しで全 ZIP を取らないこと、全行動での停止と復旧、Swift/Rust 記録の相互読み取り、
  prune/uninstall の保護、`downloadFailed(0)` と取り消しの区別、Debug フックの前後 1 回ずつ、
  タスク取り消し）が Debug `=1` で成功。静的検査 32 passed。

### フェーズ5 B-4 inAppRecords（2026-12-29）

`InAppSetup` のファイル操作（`submit`・`withdraw`・`takeRequest`・`report`・`status`・
`cancel`・`isCancelled`・`clearCancel`）を `castor-install/src/in_app.rs` と C ABI へ移した。

- **C ABI**: `castor_install_inapp_submit` / `_withdraw` / `_take_request` / `_report` /
  `_status` / `_cancel` / `_is_cancelled` / `_clear_cancel` を追加し、ABI を **21 から 22** に
  上げた。取り出した依頼と状態は `CIRQ` / `CIRS` v1（magic、u32 版 1、u8 present、あれば u32 JSON 長 + JSON）。
  状態コードは 0 成功、4 入力不正、6 Swift に任せる、7 リンク拒否（Swift は
  `CocoaError(.fileWriteInvalidFileName)` を投げる）。
- **規則**: 依頼は `createdAt` と `now` の差の絶対値が 60 秒以下、`parentPID > 1`。記録は 8 KiB 以下、
  フォルダーとファイルがシンボリックリンクでない、通常ファイルのときだけ読む。フォルダー作成時は
  作る各段を 0700 にし（既存フォルダーの権限は変えない）、書き込みは一時ファイル + rename の
  原子的書き込み（ファイル権限は既定の umask どおり）。`takeRequest` はフォルダーがリンクでなければ
  読んだ後に依頼ファイルを必ず消し、壊れた・期限切れ・大きすぎる依頼も nil を返して消す。
  キャンセルファイル名は `UUID.uuidString`（大文字）.cancel。JSON の形と日付（2001-01-01 からの秒）は
  Swift の合成 Codable と同じで、Swift が書いた記録を Rust が、Rust が書いた記録を Swift が読める。
- **Swift**: 8 つの公開関数に `backend: CoreBackend = .automatic` を足した。Rust の成功は
  `recordRust(.inAppRecords)` 1 回。リンク拒否は同じ Cocoa エラーで fallback 0。壊れた記録・
  期限切れ・再生は nil で fallback 0。Rust 側の失敗だけ 1 回 `recordFallback` して Swift 実装を使う。
  Debug では `RustPhase5TestHooks.failNext(.inAppRecords)` が 1 回失敗させる。

#### B-4 の確認結果

- `phase5_compare.py install --modules inAppRecords --seeds 400`（4,036 結果）: `SAME`、
  `inAppRecords: rust 6212, fallback 0`。
- わざと入れた間違い: 一時コピーの `in_app.rs` から `parentPID > 1` の確認を外したところ、
  `--seeds 300` で 70/3,022 件の違い（setup requests）として検出された。確認後に一時コピーと
  差し替えたライブラリを削除し、元のライブラリへ戻した。
- テスト: Rust `castor-install` 24 passed・`castor-ffi` 57 passed。Swift
  `Phase5InAppRecordsTests` 5 件（両バックエンドの同一スナップショット、記録の相互読み取り、
  期限切れ・8 KiB 超・壊れた JSON・再生、シンボリックリンクと権限、活動回数と Debug フック）が
  Debug `=1` で成功。静的検査 32 passed。

### フェーズ5 B-5 installLayout（2026-12-29）

`DesktopInstallLayout` の起動用リンク・削除・古い置き場所の引っ越しを
`castor-install/src/layout.rs` と C ABI へ移した。

- **C ABI**: `castor_install_layout_selected_root` / `_link` / `_remove` と
  `castor_install_flow_retire` を追加し、ABI を **22 から 23** に上げた。リンク/削除の要求は JSON
  （app の folder と component、root、launch_folder、legacy_roots）、引っ越しは
  legacy_root・root・component・empty_folders。状態は 0 成功、4 選択記録が不正、6 は Swift に
  任せて同じエラーを出させる（fallback 0）、8 未選択、9 占有、ほかに kernel の 1/2/3/5。
- **リンク**: 選択中の版が `app.folder` と一致すること、既存の項目が Castor のリンクであること
  （`/` 始まりはそのまま、相対はリンクのフォルダー基準。`<stem>.app` で、置き場所の親が root か
  legacyRoots、legacy では版フォルダーが消えているか、その `CastorInstall.json` の component と
  folder が一致）を確認してから、`.castor-link-<UUID>` にリンクを作り、1 回の rename で交換する。
  それ以外の実体・別の場所へのリンク・記録のない legacy 版は `occupied` のまま残す。
  削除はリンク先が選択版の app のときだけ。`URL.standardizedFileURL.path` の `/private` の
  扱い（存在する経路だけ `/private` を落とす）も合わせた。
- **引っ越し**: Swift が元のガード（新 root に選択があり、legacy に版・メタ・`CurrentInstall.json`
  のどれかがある）を確認してから legacy ロックを保持し、Rust が記録付きの版フォルダーだけを
  名前順に Trash 行動へ渡す。残っていればそこで終了し、無くなれば `CurrentInstall.json`（記録が
  読めるとき）と `.CastorInstaller` を Trash にし、`emptyFolders` を `.DS_Store` だけの間だけ
  順に消す。Trash が投げたエラーはそのまま伝わる。選択場所の判定
  （`selectedRoot`）も Rust へ移し、新しい root に選択が無く legacy に選択と実フォルダーがある
  ときだけ legacy を返す。
- **Swift**: `selectedRoot` / `linkLaunchEntry` / `removeLaunchEntry` / `retireLegacyVersions` に
  `backend: CoreBackend = .automatic` を足した。成功は `recordRust(.installLayout)` 1 回、
  Rust の kernel 失敗は 1 回 `recordFallback` して Swift 実装をやり直す。`notSelected`・`occupied`・
  `invalidManifest`・壊れた記録のデコードエラーは fallback 0。Debug では
  `RustPhase5TestHooks.failNext(.installLayout)` が 1 回失敗させる。

#### B-5 の確認結果

- `phase5_compare.py install --modules installLayout --seeds 400`（4,036 結果）: `SAME`、
  `installLayout: rust 2284, fallback 0`。
- わざと入れた間違い: 一時コピーの `layout.rs` で既存リンクの検証を常に true にしたところ、
  `--seeds 300` で 15/3,022 件の違い（install step 1〜6）として検出された。確認後に一時コピーと
  差し替えたライブラリを削除し、元のライブラリへ戻した。
- テスト: Rust `castor-install` 27 passed・`castor-ffi` 58 passed。Swift
  `Phase5InstallLayoutTests` 5 件（リンク交換・削除・占有・未選択・記録不正、legacy の規則、
  selectedRoot、引っ越しと空フォルダー掃除、Trash エラーの伝播、活動回数と Debug フック）が
  Debug `=1` で成功。静的検査 32 passed。

### フェーズ5 B-6 modelFiles（2026-12-29）

モデルの場所探しと説明ファイルの読み取り・検証を `castor-install/src/models.rs` と
`Arils/Sources/ArilsCore/Phase5ModelFilesRust.swift` へ移した。環境変数と候補フォルダーの一覧は
Swift が作り（`searchDirectories` は従来どおり）、Rust は渡された候補だけを読む。

- **C ABI**: `castor_install_models_validate` と `_locate` を追加し、ABI を **23 から 24** に
  上げた。`validate` は `kind`（0 parts.json、1 depth.json、2 feelings.json）と 1 つの候補フォルダーを受け、
  `CMDV` v1 を返す（u8 結果: 0 有効、1 無効 + u32 長 + Swift と同じ理由文、2 は Swift に任せる）。
  `locate` は候補の JSON 配列と runtime（0 Core ML、1 ONNX）を受け、`CMLC` v1（u8 見つけた +
  u32 候補番号）を返す。状態 0 以外は Rust 側の失敗で、Swift は 1 回 `recordFallback` して
  Swift 実装を使う。
- **検証範囲**: `PartModelDescription.validate()` と同じ（format 1、canvas 256〜4096 / multiple 1〜256、
  student 16〜2048 と空でない tags、body に `head`、tile 16〜1024 / overlap 1 以上かつ
  `2*overlap < tile`、factor 1 以上の有限、cull 有限、重複なし、drawOrder、モデル名に空・`/`・`\`・
  `..`・`:` なし）。`PartDepthDescription.validate()` と同じ（format 1、16〜2048、入力・深度タグが
  空でなく重複なし・深度タグは入力の部分集合、モデル名、fixed は有限かつ 0〜1）。
  `feelings.json` は `feelings` が空でなく全て既知の9感情、`max_tokens` は省略・null・整数。
  説明ファイルは 1 MiB まで（超える・0 バイト・無しは Swift と同じ `missing or oversized`）。
  読み取り失敗や JSON デコードの違いは Swift に返して元のエラーをそのまま出させる（fallback 0）。
  タグの重複・部分集合の比較は文字列の完全一致で行う（Swift の Set は正準等価も同じとみなすが、
  既存のモデル定義のタグは ASCII）。
- **探し方**: `PartModelFiles` / `PartDepthFiles` は候補を順に見て、説明が有効で runtime のモデル
  ファイル（`.mlmodelc` はフォルダー、`.onnx` はファイル）が全部ある最初のフォルダーを返す。
  `FeelingModelFiles` は feelings.json が有効な最初の候補を Rust が選び、Swift が tokenizer.json を
  読み込む（読めなければ次の候補へ）。候補の順番・receipt の読み方・環境変数の読み方は
  `14d2755` のまま。`backend: CoreBackend = .automatic` を `PartModelFiles.init` / `locate`、
  `PartDepthFiles.init` / `locate`、`FeelingModelFiles.init` / `locate` に足した。成功・該当なしは
  `recordRust(.modelFiles)`、Rust の kernel 失敗だけ `recordFallback` 1 回。Debug では
  `RustPhase5TestHooks.failNext(.modelFiles)` が 1 回失敗させる。

#### B-6 の確認結果

- 道具（`phase5_compare.py install`）は `modelFiles` を呼ばないため、比較による確認はできない
  （指示書の「道具が見ていないもの」のとおり）。代わりに専用テストを追加した。
- テスト: Rust `castor-install` 30 passed（`model_files_parts_accepts_valid_and_refuses_every_malformed_shape`
  は 28 形状、`model_files_depth_accepts_valid_and_refuses_every_malformed_shape` は 15 形状、
  `model_files_feelings_validate_rules_and_locate_order` は 12 形状を含む）・`castor-ffi` 59 passed。
  Swift `ArilsPartInferenceTests/Phase5ModelFilesTests` 5 件（parts は 28 形状、depth は 16 形状の
  Swift/Rust 比較、locate の順序と runtime、活動回数と Debug フック）と
  `CastorCoreTests/Phase5ModelFilesTests` 4 件（feelings 17 形状、記録の相互読み、tokenizer の
  読み込みと locate の読み飛ばし、活動回数と Debug フック）が Debug `=1` で成功。静的検査 32 passed。
- わざと入れた間違い: 一時コピーの `models.rs` で `overlap*2 < tile` の判定を `overlap*2 > tile` に
  緩めたところ、専用 Rust テストが「overlap half」で Valid と Invalid("refiner tiles") の不一致として
  検出した（道具は modelFiles を見ないため、専用テストでの検出）。確認後に一時コピーを削除した。

### フェーズ5 B 終了ゲート（2026-12-29）

#### `phase5_compare.py install`

- 全 B 部品のうち道具が観測する5部品（`packageCheck,zipExtract,installFlow,inAppRecords,installLayout`）を
  同時に有効にして、新しい種の範囲 seeds 20000..<22000（20,083 結果、`-DCASTOR_PHASE5_EXTRACT` 付き
  TalkCompare）で実行: **`SAME`**、`packageCheck rust 73780, installFlow rust 4706, inAppRecords rust 30573,
  installLayout rust 11603, zipExtract rust 3724`、すべて `fallback 0`。
- `modelFiles` は道具（`TalkCompare/Install.swift`）が呼ばないため比較に含めていない。専用テストで確認。
- 1回目の同じ範囲の実行では seed 21863 の install step 0 だけが 1/20,083 件違った。`--check-tool`
  （同じ 20000..<22000）は `SAME`、単独シード 21863（`packageCheck,installFlow,inAppRecords,installLayout`、
  そのシードでは zipExtract が呼ばれないため除外）も `SAME`、その後の再実行も `SAME` だった。
  B-1/B-2 のときと同じ、並列実行時の `Task.detached` の進捗通知の到着順による揺れと判断した。
- 進捗通知の途中経過（200ms ごとの `.downloading(received: 0<received<total)`）は Rust の flow でも
  Swift 側の監視タスクで出し、既存の `installerReportsDownloadProgressThenEachStep` が通ることを確認した。

#### わざと入れた間違い（全モジュール）

| 部品 | 一時コピーへ入れた間違い | 結果 |
|---|---|---|
| B-1 `packageCheck` | ZIP 名の `\` 検査を除去 | `install --modules packageCheck --seeds 2000` で 6 件の違い |
| B-2 `zipExtract` | 展開時の権限を常に 0644 に | 4,036 件中 340 件の違い |
| B-3 `installFlow` | `PreviousInstall.json` の書き込みを省略 | `install --modules installFlow --seeds 300` で 3,022 件中 351 件の違い |
| B-4 `inAppRecords` | 受取時の `parentPID > 1` 検査を除去 | `install --modules inAppRecords --seeds 300` で 3,022 件中 70 件の違い |
| B-5 `installLayout` | 既存リンクの検証を常に true に | `install --modules installLayout --seeds 300` で 3,022 件中 15 件の違い |
| B-6 `modelFiles` | `overlap*2 < tile` を `overlap*2 > tile` に緩和 | 道具は modelFiles を観測しないため専用 Rust テストで検出（`overlap half` が Valid 対 Invalid("refiner tiles")） |

#### 速さとピークメモリ

一時ディレクトリの Release の計測用 Swift 実行ファイル（`PackageIntegrity.sha256(file:)` と
`PackageZIP.extract` を同じバイナリで呼び、環境変数で Swift か Rust かを切り替え）で測った。
SHA-256 は 289,496,539 バイトのファイル、展開は 153 ファイル・合計 363,650,000 バイトの展開になる
289,496,539 バイトの ZIP。各3回を Swift/Rust 交互に測り、中央値。負荷平均は SHA の計測前 3.51/3.38/3.43、
後 3.39/3.36/3.42（macOS の 1/5/15 分）。展開の同時計測前 3.72/3.40/3.44、後 3.76/3.42/3.44。

| 処理 | Swift | Rust | 差 |
|---|---:|---:|---|
| SHA-256（289.5 MB） | 261.1 MB/秒 | 549.0 MB/秒 | 2.10 倍速い（Swift は基準 225 MB/秒より速い） |
| 展開（153ファイル・363.65MB） | 0.1913 秒（`ditto`、Swift の fallback） | 0.2180 秒（Rust） | 1.14 倍（2 倍以内） |
| SHA の最大 RSS | 298,532,864 バイト | 7,258,112 バイト | Rust は小さい |
| 展開の最大 RSS（親と子の合計を 10ms ごとに観測） | 8,144 KiB（Swift プロセス + `ditto`） | 6,480 KiB | Rust は小さい（+5% 以内） |

展開の Rust の最大 RSS は ZIP の大きさ 289.5MB の 2.3% 程度で、アーカイブの大きさ分のメモリを
足していない（ストリーミング、EOCD 末尾 65,557 バイトと 64 KiB のコピー用バッファだけ）。

#### テスト件数（最終）

| 対象 | 実測 | 合格条件 |
|---|---|---:|
| Rust `cargo test --offline --workspace` | 278 passed（conversation 62、ffi 59、format 52、gif 3、infer 31、install 30、motion 7、player 17、raster 7、rig 10） | 153 以上 |
| Arils Debug `=0` / `=1` / Release `=1` | 361 / 472 / 430 passed | 353 / 463 / 425 |
| CastorCore Debug `=0` / `=1` | 175 / 205 passed | 168 / 168 |
| CastorDesktop Debug `=0` / `=1` / Release `=1` | 137 / 201 / 183 passed | 111 / 161 / 150 |
| Mac アプリ `CastorTests`（Debug、Rust あり） | 49 passed / 0 failed（`totalTestCount` 49、UI テストは未実行） | 49 |
| Python 4 スクリプト | 88 run、83 passed、5 skipped（unittest の `OK (skipped=5)`。静的検査32件を含む） | 83（5 skipped） |

#### そのほかの合格条件

- **フェーズ4の40部品の比較**: 通常 Release（`CASTOR_RUST_CORE=1`、`-DCASTOR_RUST_COMPARE` なし、
  既定55部品）の `pet-rig`・`pet-snapshot`・`arils-motion-eval` を保存済みの全オフ `baseline-bin` と
  `scripts/rust-module-compare.py --jobs 2 --modules default --bin-dir ... --baseline-bin-dir ...`
  で比較し、`default: same; activity={}`、`report.json` の `differences = []`、89 出力すべて一致
  （`baseline` の activity も空）。負荷平均は計測前 4.06/4.97/4.47。
- **Mac アプリ Release（arm64）**: `xcodebuild -project Castor/Castor.xcodeproj -scheme Castor
  -configuration Release -destination generic/platform=macOS ARCHS=arm64 CODE_SIGNING_ALLOWED=NO`
  （`CASTOR_RUST_CORE=1`、ソースパスの remap 付き）成功。`Castor.app/Contents/MacOS/Castor` は
  22,370,296 バイト、`nm -gU` の `_castor_*` は 209 個で
  `_castor_install_flow_install`・`_castor_install_inapp_submit`・`_castor_install_layout_link`・
  `_castor_install_models_locate` を含む。バイナリと `strip -S -x` 後のコピーのどちらにも
  `/Users/` の文字列は無い。
- **ネイティブ展開**: `CastorSetup/NativeInstall.extract` は `PackageZIP.extract` を呼び、fallback に
  従来の `ditto`（Mac）／`castor_expand_zip`（Windows）を使うようにした。
- **静的検査**: `scripts/tests/test_castor_core_rs.py` 32 passed。ABI は 24
  （`CASTOR_CORE_ABI_VERSION` と `castor_core_abi_version()`、ヘッダーは
  `CastorCoreRS/include/` と `Arils/Sources/CCastorCore/include/` が一致）。

#### B の上限

| 対象 | 上限 | 理由 |
|---|---|---|
| ダウンロード/展開 | アーカイブ 2 GiB、展開合計 4 GiB、ZIP 項目 65,534、ファイル 20,000、相対パス 1,024 バイト | `PackageZIP` / 配布マニフェスト / `UpdateInventory` / `safeRelativePath` の既存上限 |
| `DesktopInstaller` の要求 JSON | 8 MiB、Release asset 65,536 件 | C ABI の詰めた要求と Claude/Release の実用上限、確保前に拒否 |
| B-3 の flow 要求 | 8 MiB、パス 1 MiB 未満 | ルートや複数 asset を含む JSON を確保前に拒否 |
| B-4 の依頼・状態 | 8 KiB、寿命 60 秒、フォルダー 0700 | `InAppSetup` の既存 `check_request_size` / `requestLifetime` |
| B-5 の layout 要求 | 1 MiB、候補 legacy ルートは要求内の配列 | 小さい経路 JSON を確保前に拒否 |
| B-6 の説明ファイル | parts.json / depth.json / feelings.json 各 1 MiB、候補 1024 件・JSON 8 MiB | Swift の説明ファイル上限 1 MiB と、候補配列を確保前に拒否 |

#### 未確認・注意（フェーズ5 B 時点）

- C-1〜C-4 は未実装（`CoreModule` の枠のみ、既定オフ）。`rustByDefault` は55件。
- Linux の `ArilsCore` / `CastorCore` ビルドは未確認（Linux は今回動かせる環境ではない）。
- Windows CI・Windows 実機、Mac 画面での目視、Intel Mac、Xcode の UI テストは未確認。
- `CastorAgentLauncher` の大きさ増加（準備時の計測）は報告事項。最終の Mac アプリ Release の
  実行ファイルの大きさは上記の 22,370,296 バイト。
- `TalkCompare` を `-DCASTOR_PHASE5_EXTRACT` 付きでビルドして `PackageZIP.extract` を通す比較は
  B 終了ゲートで確認した。`NativeInstall.extract` は `PackageZIP.extract` に置き換え、
  fallback（`ditto` / Windows の展開）は従来のものを残した。
- 共通 JSON リーダーは知らないキーの範囲外の数を Swift より厳しく断る（上記の決定）。既存の
  `castor-format` の保存ペット読み取りは `serde` のままで、フェーズ5の新しいモジュールは共通リーダーを使う。
- modelFiles のタグ比較は完全一致（既存モデルのタグは ASCII）。`FeelingModelFiles` の tokenizer 読み込みは
  Swift のまま（Rust は feelings.json の検証と候補選択）。
- `--check-tool` は準備時に text/install/local、B 終了ゲートで install（20000..<22000）が `SAME`。
  A の部品ごとの3,000シードと A 終了の30,000シードはすべて `SAME`（fallback 0）。
- CastorCore の既存 timing テスト 1 件（`cherryConnectionUsesEnergyMappingWhenSpeechEnergyIsSupplied`）は
  以前の実行で 0.000847 の差で 1 回落ち、再実行で通った。最終の `=0`/`=1` は両方成功。
- `all`（19部品を全部オン）は C の終わりに実行する（今回は C が未実装のため未実行）。

### フェーズ5 C-1 `localChat`（2026-12-29）

- Rust: `castor-conversation` に `net`（loopback 接続検査、100ミリ秒の待ち区切り、キャンセル、アイドル時間切れ）、
  `http`（1依頼1接続、`Connection: close`、圧縮・Cookie・認証なし、3xx は従わず最終応答として返す、
  Content-Length 不足は `ConnectionLost`、途中で切れた chunked は通常の終端、LF/CRLF 行、行ごとの UTF-8 置換、
  上限検査）、`websocket`（ハンドシェイクの `Sec-WebSocket-Accept` 検証、拡張の拒否、送信ごとの新しい乱数マスク、
  分割の再構成、ping への pong、壊れたフレームの close、100,000,000 バイト上限）を追加した。
  接続処理とプロトコル解析を分け、メモリ上の読み取り源でも試せるようにした。
- C ABI（ABI 25）: `castor_conversation_net_cancel_create` / `_trigger` / `_free`、
  `castor_conversation_http_request`（結果 `CHTR` version 1: status・本文）、
  `castor_conversation_http_stream_open` / `_next`（行 blob `CHLN` version 1）/ `_free` を追加した。
  状態番号は既存の 0〜5 に加えて 6 取消、7 接続不可、8 時間切れ、9 接続断、10 応答解析不可、11 対象外、12 ストリーム終端。
  `out_sent` は最初の1バイトを書いた時点で Rust が直接 1 にし、送信後の失敗・panic でも Swift が再送しない判断に使える。
- Swift: `LocalTransport` を `CastorCore` に置き、`.shared` 以外の `URLSession`、`https`、loopback 以外、
  禁止ヘッダーを含む形は最初から Swift の通信を使う（fallback 数えず）。Rust の失敗は送信前なら
  `recordFallback` 1回で Swift の通信をやり直し、送信後なら `recordFallback` 1回で接続断（URLError -1005）を返して
  再送しない。取り消しは URLError -999 で、fallback を数えない。ブロッキング呼び出しは専用 `Thread` で待ち、
  Swift の並行処理スレッドを塞がない。`LMStudioClient`・`OllamaClient`・`HTTPLineStream`・`LocalServiceProbe` と、
  `DesktopConversation` / `ArilsAILocalReview` が作る通信をこの経路に載せた。指定形式で断られたら指定なしで
  やり直す順番と回数、取り消し後はやり直さないことを保った。
- 上限: 見出し 64 KiB、1行 8 MiB、会話の答え 64 MiB、WebSocket の1通 100,000,000 バイト、音声 64 MiB、
  状態確認 128 KiB、送る本文 64 MiB。時間切れは何も届かない時間で、会話 180 秒、確認 4 秒、モデル一覧 8 秒、
  音声 120 秒、Claude の1回 24 時間（24時間は Claude 用に Swift から渡す値）。
- テスト: Rust `castor-conversation` 86件（うち通信土台 24件）、`castor-ffi` 65件（うち通信 ABI 6件）。
  Swift `CastorCore` は 214件、`CastorDesktop` は 201件（Debug、Rust あり）で成功。通信のテストは
  すべて `127.0.0.1:0` の一時ポートの偽サーバーだけを使い、固定ポートや外部アドレスにはつながない。
- 比較: Release TalkCompare（`-DCASTOR_RUST_COMPARE`）で `local --modules localChat`（seeds 0..<120、3,410結果）が
  `SAME`、`localChat: rust 4550, fallback 0`。わざと入れた間違い（chunked の大きさを16進から10進へ）は
  一時コピーで 142/342 件の違いとして検出された（例: `lm vision models` が Swift `""`、Rust `! URLError -1017`）。
- 未確認: 本物の LM Studio / Ollama / 音声 helper / Claude / Codex、Windows でのビルド・テスト（CI は push 後）、
  Mac アプリの画面。

### フェーズ5 C-2 `neuralSpeech`（2026-12-29）

- Swift: `NeuralSpeechTransport` は、作るときに `.shared` を受け取り、平文 `http` の loopback で
  `neuralSpeech` が Rust のときだけ Rust の通信を使う。外から渡された `URLSession`（偽のテスト用を含む）と
  `https` は最初から Swift のまま。音声要求・preload・状態確認は Rust の HTTP 基盤を通り、取り消しは
  同じ `X-Castor-Request-ID` で `/v1/audio/cancel` を待たずに送る（専用 `Thread` で実行し、モジュールの回数や
  Debug フックは消費しない）。モデルの取得（preload）は本人が頼んだときだけで、状態確認は
  `/v1/audio/status` だけを呼ぶ。Rust の失敗は送信前なら `recordFallback` 1回で Swift の通信をやり直し、
  送信後なら `recordFallback` 1回で URLError -1005 を返して再送しない。取り消しは URLError -999 で数えない。
- 上限: 音声 64 MiB、状態確認 128 KiB は従来の値のまま Rust でも検査する。状態確認の本文が上限を超えた場合は
  Rust の上限失敗として fallback 1回・接続断になる（従来は nil 扱いだったが、新しい上限の失敗規則に合わせた）。
- テスト: Swift `CastorCoreTests/Phase5C2NeuralSpeechTests` 7件（Rust 経路の音声・状態・preload、取り消しの
  同一 request id と1秒以内、状態確認で preload を起こさない、状態上限、非共有セッション、Debug の送信前後の
  フックと fallback 回数）。Rust 側は C-1 の HTTP/WebSocket 土台のテストを共用する。C-2 終了時点の
  Rust workspace は Debug/Release とも 308件成功（`castor-conversation` 86、`castor-ffi` 65、ほか）。
  Swift は `CastorCore` が Debug 221件・Release 209件、`CastorDesktop` が Debug 201件・Release 183件で成功
  （すべて Rust あり）。
- 比較: Release TalkCompare（`-DCASTOR_RUST_COMPARE`）で `local --modules neuralSpeech`（seeds 0..<120、3,410結果）が
  `SAME`、`neuralSpeech: rust 451, fallback 0`。わざと入れた間違い（`http_exchange` の status を1つ下げる）は
  一時コピーで 29/342 件の違いとして検出された（speech 8、speech status 10、speech preload 11）。
- 未確認: 本物の音声 helper、Windows でのビルド・テスト（CI は push 後）、Mac アプリの画面。

### フェーズ5 C-3 `claudeBridge`（2026-12-29）

- Rust: `castor-conversation` に `claude_bridge`（状態機械）と `agent`（共通の JSON・文字列・
  失敗可能な確保の補助）を追加。1回のターンは `/health`（4秒）→ `POST /v1/turn`（24時間）を
  1依頼1接続で行い、イベント行を Rust で読み取る。読めない行・空白行・型の違う任意項目は飛ばし、
  壊れた承認イベントは `malformedResponse`、エラーイベントは `bridge(message)`、結果なしの正常終了は
  `disconnected`、取り消しは正常終了でも切断でも `cancelled` を返す。承認は `approval_id` と `turn_id` が
  現在待っている組と一致するときだけ `POST /v1/approvals/<id>` を送る。承認の見出しと、
  `CodexJSONValue.formattedForDisplay` と同じ並び・空白の JSON を含む詳細も Rust で作る。
  非2xxのターン応答は本文を読み、`{"error": ...}` の文字列か
  `Claude Code bridge returned HTTP <status>.` を返す。
- C ABI（ABI 26）: `castor_conversation_claude_create` / `_free`、`_turn_open`（`CLTO`）、
  `_turn_next`（`CLNX`）、`_resolve_approval`（`CLAP`）、`_note_resolved`、`_disconnect` を追加。
  プロトコルと通信の結果は OK ブロブの `outcome` に、Rust の失敗（上限・確保・panic）だけを
  状態番号 3/5 と `out_sent` で返す。`out_sent` は `/health` か `/v1/turn` の最初の1バイトで 1 になる。
- Swift: `ClaudeCodeBridgeSession` は、`claudeBridge` が Rust で、`URLSession.shared`・平文 `http`・
  loopback（パスは空か `/`）のときだけ Rust の状態機械を使う。`https` や外から渡された `URLSession`
  （偽のテスト用を含む）は最初から Swift のまま。Rust の返す操作列（`status`・`delta`・
  `approval`・`clearPendingAndNotify`）を MainActor で順に適用し、`@Observable` の状態と画面への
  呼び出しは Swift に残す。失敗フックは送信前なら `recordFallback` 1回で Swift の `performTurn` を
  やり直し、送信後なら `recordFallback` 1回で URLError -1005 を返して再送しない。承認の解決も
  送信前フックは Swift の URLSession で1回だけやり直し（成功後に Rust の待機を `note_resolved` で消す）、
  送信後フックは -1005 で再送しない。取り消しは Rust のキャンセル旗と `/v1/turn/<id>/cancel` の
  待たない送信（`LocalTransport.fireAndForget`）で1秒以内に返し、fallback に数えない。`disconnect()` は
  Rust のセッション・設定キー・待機中の承認を消す。
- 上限: 見出し 64 KiB、1行 8 MiB、ターン応答 64 MiB（C-1 の HTTP 土台）、承認の待ち 60 秒、
  `/health` 4秒、ターン 24時間。プロンプト・作業フォルダー・性格指示は各 4 MiB までで、
  ターン JSON は送信前に 64 MiB を検査する。
- テスト: Rust `agent_tests` 7件（読めない行のスキップとセッション継続、承認詳細の Swift 互換 JSON、
  承認 ID の不一致 no-op、非2xx と `/health` 拒否、壊れた承認、結果なし終了、正常終了・切断での
  取り消し）、`castor-ffi` に Claude のブロブ2件。Swift `Phase5C3ClaudeBridgeRustTests` 10件
  （Rust 経路のターン、承認の明示操作と ID 一致、Rust 状態機械の不一致 no-op、取り消し1秒以内と
  cancel 送信、disconnect、非共有セッション/https/loopback 拒否、MainActor を止めない、
  Debug の送信前後フックと fallback 回数）。すべて 127.0.0.1:0 の偽サーバーのみを使う。
- 比較: Release TalkCompare（`-DCASTOR_RUST_COMPARE`）で `local --modules claudeBridge`
  （seeds 0..<120、3,410結果）が `SAME`、`claudeBridge: rust 1738, fallback 0`。
  わざと入れた間違い（待機中ステータスを `Waiting for approval...` に変更）は一時コピーで
  22/854 件の違いとして検出された（seeds 0..<30、claude turn 11/8/3件）。
- 未確認: 本物の Claude Code bridge、Windows でのビルド・テスト（CI は push 後）、Mac アプリの画面。

### フェーズ5 C-4 `codexServer`（2026-12-29）

- Rust: `castor-conversation` に `codex_server` を追加し、WebSocket の土台（`websocket`）に
  分割ライター `WebSocketWriter`（同じマスク生成器・書き込みロックを共有し、読み手の pong/close と
  送信フレームが混ざらない）を追加した。状態機械は要求番号（1から）、ターン番号、古いターンの一覧
  （64件、FIFOで追い出す）、`turn_armed`、待機中の承認、応答バッファ、生成画像、最終エラーを持つ。
  通知は `turn.started` の `turn/started` 特例を含めて Swift と同じ規則で振り分け、古い・取り消した
  ターンの通知は混ぜない。知らないサーバー要求には `-32601` を返し、壊れた JSON の1通は接続を切る。
  承認は要求ID（数値は f64、文字列は正準等価、オブジェクトは順不同）が待機中のものと一致するときだけ
  送る。取り消しは保留中の承認に `cancel` 結果を返し、`turn/interrupt` を送り、`turn/start` の応答が
  遅れて届いた場合もその turn ID で中断する。生成画像は data URL 接頭辞付き base64 を厳密に復号し、
  PNG/JPEG の先頭バイトと 64 MiB 上限を確認する。HTTP の `/readyz` は 4秒、WebSocket は 1通
  100,000,000 バイト、フラグメント再構成、ping/pong、送信ごとの新しいマスク、`Sec-WebSocket-Accept`
  検証、拡張の拒否、loopback の再確認、転送の不追従を土台で行う。
- C ABI（ABI 27。直しで 28）: `castor_conversation_codex_create` / `_free`、`_connect`（`CDXC`）、
  `_next_request_id`、`_send_request`（`CDXS`）、`_receive_next`（`CDXR`）、`_resolve_approval`（`CDXA`）、
  `_begin_turn`、`_arm_turn`、`_activate_turn`、`_fail_turn_start`（`CDXF`）、`_interrupt`（`CDXI`）、
  `_generated_image`、`_close`、`_cancel` を追加した。Claude と同じく、プロトコル・通信の結果は
  OK ブロブ、Rust の失敗（上限・確保・panic）だけを状態番号と `out_sent` で返す。
- Swift: `CodexAppServerSession` は、`codexServer` が Rust で、既定の `/readyz` 検査・`ws`・loopback の
  ときだけ Rust の状態機械と WebSocket を使う。`wss`、カスタムの `serviceProbe`（既存テストの継ぎ目）、
  Swift の WebSocket 接続が既にある場合は Swift のまま。`@Observable` の `isConnected` /
  `pendingApproval` と async の継続は Swift に残し、Rust が返す操作列（`status`・`delta`・`approval`・
  `clearPendingAndNotify`・`turnFinished`）を MainActor で順に適用する。`connect`・`turn/start`・
  `resolveApproval`・`interrupt` は Rust、要求の応答待ちは従来どおり Swift の継続表が扱う。失敗フックは
  `send` の送信前なら `recordFallback` 1回で Swift の `send` をやり直し、接続後の送信後なら
  `recordFallback` 1回で `.disconnected` を返して再送しない。承認解決の送信前フックは、既存の
  Rust 接続に Swift の URLSession は相乗りできないため、同じ Rust 接続で1回だけやり直す
  （会話・承認は2回送らない）。送信後フックは `.disconnected` で終わり再送しない。取り消しは
  Rust の状態機械が承認の `cancel` と `turn/interrupt` を送り、1秒以内に `CancellationError` を返す
  （fallback に数えない）。
- テスト: Rust `codex_server` 単体8件（通知の振り分け、64件の古いターン、生成画像の復号、権限詳細の
  Swift 互換 JSON、値の等価、封筒、ターン状態機械、未知要求の `-32601` と承認不一致 no-op）、
  `transport_tests` に 100,000,000 バイトの分割メッセージ受入と 100,000,001 バイト拒否（1009）、
  分割ライターのテストを追加、`castor-ffi` に Codex の基本テスト1件。Swift
  `Phase5C4CodexRustTests` 13件（Rust 経路の接続・要求列・ターン、承認の明示操作と ID、未知要求と
  壊れたメッセージ、取り消しと古い通知の遮断、取り消し後の遅れた `turn/start` 応答の中断、
  フラグメント・ping/pong・1MiB 超の1通、base64 画像、loopback/ハンドシェイク拒否、`/readyz` の
  転送不追従と MainActor を止めないこと、disconnect、Debug の送信前後フックと承認フック）。
- 比較: モジュールを有効にする前の Release TalkCompare（`-DCASTOR_RUST_COMPARE`）で
  `local --modules codexServer`（seeds 0..<120、3,410結果）が `SAME`、`codexServer: rust 4894,
  fallback 0`。わざと入れた間違い（待機中ステータスを `Waiting for approval...` に変更）は一時コピーで
  11/854 件の違いとして検出された（seeds 0..<30、codex turn 5/4/2件）。
- 未確認: 本物の Codex App Server、Windows でのビルド・テスト（CI は push 後）、Mac アプリの画面。

### フェーズ5 最終ゲート（2026-12-29）

#### 19部品と `all`

`CoreModule.rustByDefault` は **59件**（フェーズ4の40件＋フェーズ5の19件）で、19件すべてが
`rustByDefault` に入っていることを `CoreBackendTests` と `scripts/tests/test_castor_core_rs.py` で確認した。
追加 crate は準備で入れた `sha2 0.10.9`（`default-features = false`、`castor-install` だけ）、
`flate2 1.1.11`（`default-features = false`, `rust_backend`、`castor-install` だけ）、
`unicode-segmentation 1.14.0`（`castor-conversation` だけ）の3つだけで、追加はない。ライセンス表示は
`THIRD_PARTY_NOTICES.md` にあり、静的検査32件を含む Python 4 本のテストが通る。ABI は **27**（直しで 28）
（`CASTOR_CORE_ABI_VERSION` と `castor_core_abi_version()`、`CastorCoreRS/include/` と
`Arils/Sources/CCastorCore/include/` の全ヘッダーが一致）。

- 6部品を解放する前の C-3/C-4 単独比較は、どちらも Release TalkCompare（`-DCASTOR_RUST_COMPARE`）で
  seeds 0..<120 が `SAME`（`claudeBridge: rust 1738, fallback 0`、`codexServer: rust 4894, fallback 0`）。
- 新しい種での C 終了比較: `phase5_compare.py local --modules
  localChat,neuralSpeech,claudeBridge,codexServer --first 5000 --seeds 600`（Release TalkCompare、
  `-DCASTOR_RUST_COMPARE -DCASTOR_PHASE5_EXTRACT`）は **`SAME`**。seeds 5000..<5600、17,048 結果。
  `claudeBridge rust 8477, fallback 0`、`codexServer rust 25483, fallback 0`、
  `localChat rust 18199, fallback 0`、`neuralSpeech rust 2253, fallback 0`。
  出力には `once only: 5184 codex turn 0 (the same in 3 runs alone)` が1行出た（道具が両側3回ずつ
  やり直して全部一致を確認したもの）。
- 全19部品をオンにした `phase5_compare.py all --modules <19件すべて> --first 100000`（同じ Release
  TalkCompare、既定の種数は text 3000・install 400・local 120）は3モードとも **`SAME`**。
  - text: seeds 100000..<103000、50,056 結果。agentRouting 3000、aiAlignment 4566、
    desktopPreferences 1477、feelingTokens 11403、modelNames 12000、replyParse 3000、
    sentenceStream 54425、speechSegments 30000、waveDecode 1393。すべて fallback 0。
  - install: seeds 100000..<100400、3,972 結果。inAppRecords 6133、installFlow 914、
    installLayout 2261、packageCheck 14443、zipExtract 806。すべて fallback 0。
  - local: seeds 100000..<100120、3,410 結果。claudeBridge 1622、codexServer 5191、
    localChat 3625、neuralSpeech 453、replyParse 63、waveDecode 81。すべて fallback 0。
  - `modelFiles` は道具（`TalkCompare/Install.swift`）が呼ばないため `all` の出力に現れない。
    専用の `Phase5ModelFilesTests`（20種類超の壊れた形と locate）が CastorCore のテストで成功する。
- わざと入れた間違い（一時コピー、種 0..<30）:
  - C-3: 待機中ステータスを `Waiting for approval...` に変更 → **22/854 件の違い**で検出
    （claude turn 2が11件、0が8件、1が3件）。
  - C-4: 待機中ステータスを `Waiting for approval...` に変更 → **11/854 件の違い**で検出
    （codex turn 2が5件、0が4件、1が2件）。
  - これより前の部品のわざと入れた間違いは、A/B の各節と部品表のとおり（`modelFiles` だけは道具が
    観測しないため専用テストで検出）。

#### フェーズ4の40部品の比較

- 通常 Release（`CASTOR_RUST_CORE=1`、`-DCASTOR_RUST_COMPARE` なし、既定59部品）で
  `pet-rig`・`pet-snapshot`・`arils-motion-eval` をビルドし、`scripts/rust-module-compare.py --modules default
  --jobs 2 --bin-dir <新ビルド> --baseline-bin-dir <保存済み全オフ baseline-bin>` を実行した。
  結果は `default: same; activity={}; ... differences = []`、activity_problems なし（終了番号0）。
  通常 Release では `RustCoreActivity` の計数がコンパイルされないため activity は空で、baseline 側も空。
- `scripts/rust-migration-baseline.py --label phase5-final --repeat 1` を通常 Release の同じ道具で実行し、
  保存済みの `a8-evidence/baseline-51.log`（`14d2755` の51出力）と照合した。motion と10枚×5モードの
  51ハッシュがすべて一致した。

#### テスト件数（最終）

| 対象 | 実測 | 合格条件 |
|---|---|---:|
| Rust `cargo test --offline --workspace`（Debug / Release） | どちらも 328 passed（conversation 103、ffi 68、format 52、gif 3、infer 31、install 30、motion 7、player 17、raster 7、rig 10） | 153 以上 |
| Arils Debug `=0` / `=1` / Release `=1` | 361 / 472 / 430 passed | 353 / 463 / 425 |
| CastorCore Debug `=0` / `=1` / Release `=1` | 175 / 244 / 226 passed | 168 / 168 / — |
| CastorDesktop Debug `=0` / `=1` / Release `=1` | 137 / 201 / 183 passed | 111 / 161 / 150 |
| Mac アプリ `CastorTests`（Debug、Rust あり） | 49 passed / 0 failed / 0 skipped（`resultBundle` の `passedTests` 49、UI テストは未実行） | 49 |
| Python 4 スクリプト | 88 run、83 passed、5 skipped（`OK (skipped=5)`、静的検査32件を含む） | 83（5 skipped） |

#### Mac アプリ Release（arm64）

`xcodebuild -project Castor/Castor.xcodeproj -scheme Castor -configuration Release
-destination 'generic/platform=macOS' ARCHS=arm64 CODE_SIGNING_ALLOWED=NO`（`CASTOR_RUST_CORE=1`）が成功。
`Castor.app/Contents/MacOS/Castor` は **25,187,848 バイト**、`nm -gU` の `_castor_*` は **238 個**で、
`_castor_conversation_claude_*` が7個、`_castor_conversation_codex_*` が15個（`_create` / `_free` /
`_turn_open` / `_turn_next` / `_resolve_approval` / `_note_resolved` / `_disconnect` /
`_connect` / `_next_request_id` / `_send_request` / `_receive_next` / `_begin_turn` / `_arm_turn` /
`_activate_turn` / `_fail_turn_start` / `_interrupt` / `_generated_image` / `_close` / `_cancel`）を
含む。バイナリと `strip -S -x` 後のコピー（12,183,160 バイト）のどちらにも `/Users/` の文字列はない。
ステージした `libcastor_core.a` は 29,537,880 バイト。

#### 速さとメモリ・上限

- C-3/C-4 の部品は1回の判定・文字列処理が1ミリ秒未満のため、速さの条件はない。比較の所要時間に
  目立つ悪化はない（`local` 120種で約54〜58秒、600種で287秒、`all` の text 4秒・install 43秒・
  local 58秒）。SHA-256 と ZIP 展開の実測（549.0 MB/秒、0.2180秒、`ditto` の1.14倍、最大 RSS は
  展開で6,480 KiB）は B 終了ゲートから変わらない。C の通信は1行・1通ごとに上限を検査して
  ストリーミングし、WebSocket の100,000,000バイトの1通は Rust テストで分割再構成を含めて確認した
  （一時的に入力と結果を保持する以外、接続ごとの常駐メモリは小さい）。
- 最終的な上限: 通常入力 4 MiB、`tokenizer.json` 64 MiB、ZIP 2 GiB・展開合計 4 GiB・項目 65,534・
  ファイル 20,000・相対パス 1,024 バイト、Setup 依頼 8 KiB・寿命60秒、C の HTTP 見出し 64 KiB・
  1行 8 MiB・会話応答 64 MiB・送る本文 64 MiB・音声 64 MiB・状態確認 128 KiB・WebSocket 1通
  100,000,000 バイト、Claude の入力文字列 各4 MiB・ターン JSON 64 MiB・`/health` 4秒・ターン24時間・
  承認60秒、Codex の生成画像テキスト 90,000,000 バイト・復号後 64 MiB・古いターン64件。

#### この文書と違うやり方をした所・注意

- C-4 の承認解決で Rust が「送る前」に失敗した場合、Swift の URLSession は既に開いている Rust の
  TCP 接続に相乗りできないため、同じ Rust 接続でもう一度だけ送る（`recordFallback` は1回、承認は
  1回だけ送る）。ターンの送信前失敗は Swift の `send` 全体をやり直し、送信後失敗は再送せず
  `.disconnected` を返す。C-3 の承認は送信前失敗なら Swift の URLSession でやり直す。
- C-3 で Rust 経路が確立したセッション ID は Rust 側に保持され、同じセッションの後続ターンが
  Rust の失敗で Swift にフォールバックした場合、Swift 側の `sessionID` には引き継がれない
  （次の Rust ターンでは Rust 側の値を使う）。C-4 でも Rust 経路の要求番号は Rust が持ち、同じ
  接続の途中で Swift の URLSession 接続へ移るのは接続断・フォールバック時だけ。
- C-3 の `/health` と C-4 の `/readyz` は各モジュールの Rust 通信から直接行い、`localChat` の回数には
  数えない。C-3 の取り消し送信は待たない `LocalTransport.fireAndForget` を使う。
- 未確認: 本物の LM Studio・Ollama・Claude Code・Codex App Server・音声 helper、Windows/Linux の
  ビルドと CI（push 後）、Mac アプリの画面、UI テスト。push はしていない。

### フェーズ5の直し（2026-12-29）

- **Codex の書き込み時間切れ**: `TransportIo::write_all` / `read_some` が、作ったときや最後に読めたときではなく、呼び出しの前に `last` を更新するようにした。書き込み・読み込み・詰まった書き込みの Rust テストと、書き込み時間切れを 200 ms に短くした Debug 用の Codex 承認遅延テストを追加。テスト専用の `castor_conversation_codex_set_write_timeout_ms` を足したため ABI を 27→28 にした。
- **Rust 失敗後の Swift 送信先**: `LocalTransport` に `allowRust` を明示する引数を足し、`LMStudioClient` / `OllamaClient` / `LocalServiceProbe` / `HTTPLineStream` を通して渡すようにした。`DesktopConversation` と `ArilsAILocalReview` の4入口は常に転送を断る `LocalRedirectPolicy` 付きセッションを作り、Rust を送信前に失敗させた場合も 307 で止まって転送先へ1バイトも送らないことをテストした（`Phase5LocalRedirectTests` 5件、Rust 失敗あり/なしの4入口と `https://localhost`）。
- **Windows ビルド**: `castor-install/src/fsutil.rs` の Windows 用 `replace_file_atomic` 名、`tests.rs` の symlink を使うテストの `#[cfg(unix)]` 分離と非リンク部分の別テスト、C-3/C-4 の Swift テストの `#if !os(Windows)` を修正した。`castor-rust-core-check.yml` に macOS/Windows の `swift test --package-path CastorCore` を追加した。未使用の import・変数警告も消した。
- **Windows の接続待ち**: `connect_loopback` を候補ごとの専用スレッドにし、100 ms ごとに結果と取り消しを見る形に変更。断られた接続は `CannotConnect` をすぐ返し、`localhost` は候補ごとに最大3秒待つ。閉じたポートへの `127.0.0.1`・`::1`・`localhost` が5秒以内に `CannotConnect` になるテストと、キャンセルのテストを追加した。
- **Windows の書き込み確定**: `flush_path` は Windows で `OpenOptions::new().write(true)`（作らない・縮めない）を使い、フォルダーは何もせず `true` を返すようにした。Mac/Linux は従来どおり。ファイル・フォルダー・存在しないパスのテストを追加した。
- **小さな直し**: `neuralSpeechRustRoutesAudioAndStatusWithoutFetchingModel` は製品の1秒を変えず、テスト側でタイムアウト時だけ最大3回やり直すようにした。
- 修正後の確認: Rust `cargo test --offline --workspace` **335 passed**（Debug/Release とも）、CastorCore Debug `=0` 175 / `=1` **245**、CastorDesktop Debug `=0` 137 / `=1` **206**、Arils Debug `=0` 361 / `=1` **472**、Python 4本 **88 run / 83 passed / 5 skipped**（静的検査32件）。`cargo check --offline --workspace --tests` は `x86_64-pc-windows-gnu` と `x86_64-unknown-linux-gnu` の両方で成功し警告なし。`phase5_compare.py local` は新しい種 7000..<7300 の300個、`install` は 30000..<30300 の300個でどちらも `SAME`（`fallback 0`）。

**本人が採用と決めたこと（2026-12-29）**: 次は今の実装のまま採用する。

- `CastorAgentLauncher` の Release サイズ +2.83 MiB（リンク構成は変えない）。
- 未知のキーの中に範囲外の数がある JSON は、Rust が断って Swift に戻す。
- 音声の状態の返事が 128 KiB を超えたらエラーにする。
- Codex の承認が送信前に失敗したら、同じ接続で1回だけやり直す（時間切れ修正後も、サーバーに届くのは1回だけ）。

## 11/29 の計測結果とわかったこと

ブランチ `claude/rust-core`（`claude/rust-gif-core` の段階0の上に、手元にあった最新の動きの調整3コミットを含めて作った）。
Mac の数字は M5、Release ビルド。Windows は CI のみで、実機では一度も動かしていない。

| 段階 | 移したもの | 出力の一致 | 速さ | Windows CI |
|---|---|---|---|---|
| 0 | GIF 書き出し（`castor-gif`） | バイト単位で同じ（Rust/Swift 比較テスト、実キャラクターの GIF） | 60フレーム 1.25〜1.72秒 → 0.60〜1.00秒 | Rust のテスト・リンク・Win32 Release ビルド成功 |
| 1 | Windows の CPU 描画と縮小（`castor-raster`） | 30フレーム×深度あり/なしでバイト単位で同じ。保存済みキャラクターの絵も同じ | 1フレーム（動き込み）260×340: 1.9〜2.2 → 1.3〜1.5 ms、520×680: 6.9〜7.4 → 4.6〜5.6 ms | push 済み。下記の既存の失敗以外は成功 |
| 2 | キャラクター作りの画像処理（`castor-rig`）: 穴埋め、被写体マスク（推定・補正・合成・候補）、深度（シルエット・顔に合わせたリボン）、パーツの切り出し、検査（整合性・姿勢の掃引）、パーツ計画・キーフォーム・深度リグ、顔の推定・確認・ランドマーク配置、2枚の組の色の比較、解析用の縮小 | 部品ごとに Rust/Swift 比較テストでビット/バイト単位で同じ。実イラスト4枚（st_001/008/014/022）から作ったキャラクターのファイルが Rust あり・なしでバイト単位で同じ | 作成全体が CPU 約76ms なので体感差なし（目的は実装の共有） | Mac の Arils テストに追加 |
| 3 | 動きと再生（`castor-motion`、`castor-player`）: ばね、髪の揺れ、モーションコントローラー（瞬き・視線・呼吸・揺れ・口パクほか全層）、口パクの音声解析と時間割り、2D/3D 変形 | 数百フレームのパラメータ列と変形後の頂点がビット単位で同じ。全部 Rust にした版と Swift だけの版で、実キャラクターの絵4枚と GIF が同じ | 動きの計算は91フレームで約10ms しかなく、速さは変わらない（目的は実装の共有） | Mac の Arils テストに追加 |

わかったこと:
- 1フレームの時間はほぼ全部が描画（Time Profiler で 371ms 中 329ms）。速さに効くのは段階1だけで、段階2・3は実装を1つにするのが目的になる。
- Swift の `Float.pi` は切り捨てた値（0x40490FDA）で、Rust の `PI`（0x40490FDB）と1ulp違う。Rust 側は Swift の値を使う。
- 段階0〜3の Rust はすべて外部 crate なし。
- ビット単位で揃えるために守っていること: Swift の `min`/`max` の比較の向き（NaN と同値の扱い）、Apple の simd 行列×ベクトルは
  融合積和（Apple だけ `mul_add`）、同じ角度の `sin`/`cos` を LLVM が `sincos` にまとめないよう別々に呼ぶ（フェーズ1で
  Release 最適化 Swift は `__sincosf_stret` にまとめ、Debug は別々に呼ぶと確認し、FFI の切り替えを足した）、`pow(x, 2)` は
  Swift 側も明示的な2乗にした（-Onone で `powf` になり 0.3% の入力で違った）、`Int(Float)` は切り捨て・`rounded()` は四捨五入。
- 11/29 の時点のテスト数（Mac、Rust あり）: Arils 160+75+6+22、Desktop 60。Swift だけ: Arils 146+69+6+21（Rust 比較テストを除く）。
- 11/29 の時点で意図して Swift に残したもの（どれも数行の計算で、呼び出しの手間の方が大きい。中で使う部品は Rust を通る）:
  `BindingSynthesizer` のリグのひな形、`HeadDisocclusionEnvelope`（定数の角度の sin/cos がコンパイル時に畳まれる）、
  3D 整合性の `RenderProjectionContract.project` 呼び出し、`PoseSweepValidation` の上限の選択、`QualityTurnModel` /
  `QualityHybridTurnModel` / `QualityRegistrationLayout` の目標値と配置の計算（ばねは Rust）、Mac だけの Accelerate 版の口パク解析（フェーズ3で共通の FFT に移行し、Accelerate は `.swift` のときだけ使う）。
- Vision / Core ML / ONNX Runtime の呼び出しは計画どおり OS 側のまま。
- 11/29 の Mac アプリ（Rust を既定にした状態）は Release ビルド成功、Rust の関数44個がリンクされた。Mac アプリの単体テスト41件成功。
  実際の画面での作成・表示・GIF の確認はまだ。
- 11/29 の CI の Windows ジョブは「インストーラの ZIP 展開（日本語・空白・引用符のパス）」で落ちていた。Rust を入れる前の元のコミット
  （`codex/fix-gif-share-window`、run 46218969928）でも同じ所で落ちるので、今回の変更とは別の既存の問題。テストの出力を
  バイトで読むようにしたので、次の実行で理由が読めるはず。

## 速くならないもの

- Mac の描画（Metal）と、ML（Core ML、ONNX Runtime、See-through）。計算の大半が GPU やモデルの中にあるため。
- 会話の待ち時間。大半は LM Studio / Ollama や外部の agent の中にある。

## 本人に決めてほしいこと

- フェーズ1で比較に通った `gif`・`spring`・`sway`・`deformation`・`raster`・`motion` を `rustByDefault` に入れた。
  残りをフェーズ3でオンにしてよいか（比較テストが通ったものから進める）。
- B で移した `surfaceGrip`・`surfacePatch`・`surfaceMotion` は比較に通ったが既定オフのまま。いつ既定にするか
  （実画像で `deform` まで通す追加の比較をするかも含めて）。
- フェーズ2で保存形式の書き込みを Rust にする前に、`plist` の Float を4バイトで書く方法と、古い版のファイルでの確認範囲。
- 外部 crate を使ってよい範囲（すでに許可した6つ以外。画像の読み込み、通信、GPU など）。
- Swift 版をいつ消すか（フェーズ6。それまでは直すときに2か所直す手間がある）。
- Rust `1.100.1` をこの Mac の rustup に追加ダウンロードしてよいか（まだ `stable` が同じ 1.100.1 なので、手元の検証は `RUSTUP_TOOLCHAIN=stable` で代用した）。
  ダウンロードしない場合は `rustup toolchain link 1.100.1-aarch64-apple-darwin ~/.rustup/toolchains/stable-aarch64-apple-darwin` のように既存の toolchain へ別名を付ける方法がある。
- 変更を push して Windows CI を回してよいか（Windows 実機と `panic = "unwind"` の Windows リンクはまだ未確認）。
