# Castor の段階的な Rust 化（2026-12-26 改訂）

Castor の共通部分・計算部分・パイプライン・保存形式を、画面（Mac の SwiftUI / Windows の Win32・WebView2）と
OS 固有の薄いアダプタを残して、段階的に Rust へ移す。11/11 の「最初から Tauri に移る」計画
（`Castor-3D-lab/runs/seethrough/RUST_PLAN.md`）は使わない。

この文書は計画と、フェーズ0までの実測結果。「未計測」「見込み」と書いたものは実測ではない。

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
- **外部 crate**: 許可リスト制。`serde`、`serde_json`、`plist`、`png`、`flate2`、`sha2` は利用してよい。
  それ以外は理由・ライセンス・依存の数を書いて本人に確認する。`tokio` のような大きな枠組みは避ける。
  使うときは版を固定し、`THIRD_PARTY_NOTICES.md` へ同じ変更で追記する。フェーズ0では外部 crate を足していない。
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
| Rust の部品（crate） | `CastorCoreRS/<部品名>/`。中身だけの普通の Rust（`castor-gif`、`castor-raster`、`castor-rig`、`castor-motion`、`castor-player`） |
| C の窓口 | `CastorCoreRS/castor-ffi` だけが静的ライブラリ（`castor_core`）。全部の C 関数をここに置き、アプリに Rust の標準ライブラリが1つだけ入るようにする |
| C の取り決め（ヘッダー） | `CastorCoreRS/include/*.h`（`castor_core.h` がまとめ）。`scripts/build-castor-core-rs.py` が `Arils/Sources/CCastorCore/` へ写す |
| SwiftPM の C ターゲット | `Arils` パッケージの `CCastorCore`。`CASTOR_RUST_CORE=1` のときだけ存在し、`CastorDesktop` は Arils の product として使う。Xcode（Mac アプリ）は変数を設定しないので、置いてある静的ライブラリをリンクする |
| 切り替え | `ArilsCore` の `CoreBackend`（`.automatic` / `.swift` / `.rust`）と `CoreModule`。`.automatic` は `CoreModule.rustByDefault` に入っているモジュールだけ Rust（フェーズ0では空）。`.swift` は常に Swift、`.rust` は常に Rust。Debug だけ `CASTOR_RUST_MODULES=motion,gif` で足せる |
| Swift の包み | 今の Swift ファイルの中。Rust がエラーを返したら Swift 版へ切り替えて続け、状態を持つもの（モーション、描画）は切り替えをログに残す |
| Rust 単体のテスト | 各 crate の `tests` と `castor-ffi` の `#[cfg(test)]`。Swift 版で作った正解データ（golden）と比べる |
| 同じ出力のテスト | 各 Swift テストターゲットの中。`#if CASTOR_RUST_CORE` のときだけ動く。不一致は `withKnownIssue` で理由を付けて残す |
| 取り決めの静的検査 | `scripts/tests/test_castor_core_rs.py`。ヘッダーと書き出し関数の一致、全 FFI 関数が `castor_ffi!` マクロを通ること、外部 crate の許可リスト、切り替えの既定が空であること、CI の固定を検査する |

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
| 1 | `castor-motion` `castor-player` `castor-raster` `castor-gif` を今の Swift 版に追いつかせ、一致したものからオン | Rust 側に無いもの（`TugLayer`、`BlinkFade`、`SurfacePatch`、`SurfaceGrip`、`ClothGrip`、`clothPinch`、部品ごとの重力）を移植する。Mac では画面での確認も必要 |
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
| `lipSyncAnalyzer` | 範囲不足 | `ArilsMotionTests/RustLipSyncParityTests` | 一致しているのは Windows 用の portable 計算とだけ。Mac が今使う Accelerate の計算とは `form` が最大 0.0000028 違う。既定オンは未承認 |
| `lipSyncTimeline` | 範囲不足 | `ArilsMotionTests/RustLipSyncParityTests` | 同上（Accelerate の計算とは最大 0.0000028 違う）。既定オンは未承認 |
| `deformation` | 不一致（範囲不足） | `ArilsRigTests/RustDeformationParityTests` | 既存の op の比較テストはビット一致だが、`clothPinch` を持つリグでは Swift に戻る。10枚・動く場面・動作記録も未確認 |
| `raster` | 不一致 | `PetRuntimeTests/RustRasterParityTests` | オンにすると3つ変わる: ①閉じかけた目が薄くならない（10枚中10枚で違う）②つかむ操作が反応しない ③つまんだ絵の細かい網と陰影が出ない。Mac アプリでは使わない（Windows の `CastorPet` と開発用ツールだけ） |
| `gif` | 範囲不足 | `PetRuntimeTests/GIFClipTests` | GIF バイト一致の比較テストはあるが、10枚・動く場面・動作記録はフェーズ1で確認する。Mac アプリでは使わない（Mac の GIF は ImageIO。使うのは Windows の `CastorPet` と開発用ツールだけ） |
| `subjectMask` | 範囲不足 | `ArilsRigTests/RustSubjectMaskParityTests` | 比較テストは一致。4条件（10枚・動く場面・動作記録）は未確認（フェーズ3） |
| `maskRefinement` | 範囲不足 | `ArilsRigTests/RustMaskRefinementParityTests` | 同上（フェーズ3） |
| `maskFusion` | 範囲不足 | `ArilsRigTests/RustMaskFusionParityTests` | 同上（フェーズ3） |
| `subjectCandidates` | 範囲不足 | `ArilsRigTests/RustMaskFusionParityTests` | 同上（フェーズ3） |
| `downscale` | 範囲不足 | `ArilsRigTests/RustFaceReviewParityTests` | 同上（フェーズ3） |
| `holeFiller` | 範囲不足 | `ArilsRigTests/RustHoleFillerParityTests` | 比較テストは一致（5ケース）。4条件は未確認（フェーズ3） |
| `layers` | 不一致 | `ArilsRigTests/RustLayerExtractionParityTests`（known issue 6） | オンにすると10枚中10枚でキャラクターの作成が失敗する（大きさ0の口の中の絵を作るため）。`castor_rig_layers_get` が失敗しても Swift に戻らず空の層になる。`mouthCavity` と瞳孔分割も Rust に無い |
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
  融合積和（Apple だけ `mul_add`）、同じ角度の `sin`/`cos` を LLVM が `sincos` にまとめないよう別々に呼ぶ、`pow(x, 2)` は
  Swift 側も明示的な2乗にした（-Onone で `powf` になり 0.3% の入力で違った）、`Int(Float)` は切り捨て・`rounded()` は四捨五入。
- 11/29 の時点のテスト数（Mac、Rust あり）: Arils 160+75+6+22、Desktop 60。Swift だけ: Arils 146+69+6+21（Rust 比較テストを除く）。
- 11/29 の時点で意図して Swift に残したもの（どれも数行の計算で、呼び出しの手間の方が大きい。中で使う部品は Rust を通る）:
  `BindingSynthesizer` のリグのひな形、`HeadDisocclusionEnvelope`（定数の角度の sin/cos がコンパイル時に畳まれる）、
  3D 整合性の `RenderProjectionContract.project` 呼び出し、`PoseSweepValidation` の上限の選択、`QualityTurnModel` /
  `QualityHybridTurnModel` / `QualityRegistrationLayout` の目標値と配置の計算（ばねは Rust）、Mac だけの Accelerate 版の口パク解析。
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

- フェーズ1で `castor-motion` / `castor-player` / `castor-raster` / `castor-gif` を Swift 版に追いつかせたあと、
  どのモジュールから `rustByDefault` に入れるか（比較テストが通ったものから、で進めてよいか）。
- フェーズ2で保存形式の書き込みを Rust にする前に、`plist` の Float を4バイトで書く方法と、古い版のファイルでの確認範囲。
- 外部 crate を使ってよい範囲（すでに許可した6つ以外。画像の読み込み、通信、GPU など）。
- Swift 版をいつ消すか（フェーズ6。それまでは直すときに2か所直す手間がある）。
- Rust `1.100.1` をこの Mac の rustup に追加ダウンロードしてよいか（まだ `stable` が同じ 1.100.1 なので、手元の検証は `RUSTUP_TOOLCHAIN=stable` で代用した）。
  ダウンロードしない場合は `rustup toolchain link 1.100.1-aarch64-apple-darwin ~/.rustup/toolchains/stable-aarch64-apple-darwin` のように既存の toolchain へ別名を付ける方法がある。
- 変更を push して Windows CI を回してよいか（Windows 実機と `panic = "unwind"` の Windows リンクはまだ未確認）。
