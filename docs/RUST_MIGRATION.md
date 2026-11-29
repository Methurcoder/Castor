# Castor の段階的な Rust 化（2026-11-29）

本人の希望で、Castor 全体を少しずつ Rust にする。11/11 の「最初から Tauri に移る」計画
（`Castor-3D-lab/runs/seethrough/RUST_PLAN.md`）は使わない。DeepSeek が 11/29 に作った
GIF 書き出し（`CastorCoreRS/castor-gif`）と同じ形を、他の部分へ広げる。

この文書は計画。「未計測」「見込み」と書いたものは実測ではない。

## 1. 方針

- **画面は今のまま。** Mac は SwiftUI、Windows は WebView2 のまま残し、OS に関係しない処理を1つずつ Rust にする。
  画面をどうするか（Tauri にするか、今のままにするか）は段階4の後に決める。
- **いつでも Swift に戻せる。** Rust は `CASTOR_RUST_CORE=1` のときだけリンクし、なければ今の Swift 実装で動く。
  Swift 側は `.automatic / .swift / .rust` を選べる薄い包みにする（`GIFStream` と同じ形）。
- **出力が同じことを毎回テストする。** 各部分に「同じ入力で Swift 版と Rust 版の出力が同じ」テストを付ける。
  整数の出力（画像、GIF、JSON）はバイト単位で同じ。浮動小数の出力は、許す差を部分ごとに決めて文書に書く。
- **速さを毎回測る。** 移す前と後で同じ入力・同じ手順で測り、結果をこの文書に残す。速くならない部分は、
  「1つの実装を両 OS で使う」以外の理由がなければ後回しにする。
- **途中で止めても製品は壊れない。** どの段階で止めても、アプリはそのまま配れる状態を保つ。

## 2. 守ること（AGENTS.md の約束）

- 保存形式、保存キー（`Pomegranate.*`）、bundle ID（`dev.pomegranate.prototype`）、`CastorPet.json` と旧ファイルの fallback を変えない。
- localhost 限定の接続、操作ごとの承認、fallback を保つ。Rust 側から新しい外部通信をしない。
- Rust の外部ライブラリ（crate）は原則使わない。使うときは、バージョン固定・ライセンス確認・`THIRD_PARTY_NOTICES.md` への追記を同じ変更で行う。
- CI のアクションはコミット ID で固定する（今の `dtolnay/rust-toolchain@stable` は直す）。
- 開発での検査と、実機・GUI での確認を分けて書く。Windows で実際に動かしていないものを「完了」と呼ばない。
- push・Release の前には必ず本人に声をかける。

## 3. 共通の作り（castor-gif と同じ）

| もの | 場所 |
|---|---|
| Rust の部品（crate） | `CastorCoreRS/<部品名>/`。中身だけの普通の Rust（`castor-gif`、`castor-raster`、`castor-rig`、`castor-motion`） |
| C の窓口 | `CastorCoreRS/castor-ffi` だけが静的ライブラリ（`castor_core`）。全部の C 関数をここに置き、アプリに Rust の標準ライブラリが1つだけ入るようにする |
| C の取り決め（ヘッダー） | `CastorCoreRS/include/*.h`（`castor_core.h` がまとめ）。`scripts/build-castor-core-rs.py` が `Arils/Sources/CCastorCore/` へ写す |
| SwiftPM の C ターゲット | `Arils` パッケージの `CCastorCore`。`CASTOR_RUST_CORE=1` のときだけ存在し、`CastorDesktop` は Arils の product として使う。Xcode（Mac アプリ）は変数を設定しないので Swift のまま |
| Swift の包み | 今の Swift ファイルの中。Rust がなければ Swift 版を使う |
| Rust 単体のテスト | 各 crate の `tests`。Swift 版で作った正解データ（golden）と比べる |
| 同じ出力のテスト | 各 Swift テストターゲットの中。`#if CASTOR_RUST_CORE` のときだけ動く |
| 取り決めの静的検査 | `scripts/tests/test_castor_core_rs.py` を部品ごとに広げる |

境界の約束:
- 呼び出しはまとめる。1フレームに何百回も Rust を呼ばず、「1フレーム分を1回」で渡す（呼び出しのたびの手間を抑える）。
- メモリの持ち主をはっきりさせる。Rust が作ったものは Rust の解放関数で解放する（`castor_gif_buffer_free` と同じ）。
- Rust 側で panic しない。不正な入力は状態コードで返す（`panic = "abort"` のため、panic はアプリ終了になる）。

## 4. 段階

規模は 11/29 時点のこのブランチの Swift 行数（テストを除く）。

### 段階0: GIF を仕上げる（DeepSeek の作業）

- 中身: `CastorCoreRS/castor-gif`（Rust 約500行）。Windows の GIF 書き出しだけ。
- 11/29 の Mac での確認: Rust テスト3件、取り決め7件、PetRuntime テスト60件（Rust あり）/59件（なし）が成功。
  Swift 版と Rust 版の出力はバイト単位で同じ。384px・60フレームで 1.25〜1.72秒 → 0.60〜1.00秒（約2倍）。Mac アプリのビルド成功。
- 残り: Windows で Rust と Swift がリンクできるかの確認（CI。push が要るので本人に確認）、CI アクションの固定、
  AGENTS.md の一覧への追加、ほかの変更と分けてコミット。
- 完了条件: Windows CI が `CASTOR_RUST_CORE=1` で成功し、Windows の実機で GIF を1回書き出せる。
- **段階1以降は、Windows でのリンクが確かめられてから始める。**

### 段階1: Windows の描画（PetRuntime）

- 中身: `PetPlayer.swift`（286行）の CPU 描画と、`PixelBuffers.swift` の合成。Windows でキャラクターを毎フレーム描く部分。
- 速さ: 今は Mac で 9.4〜10.5 ms/フレーム（260×340、Standard、91フレーム）。Rust にして、まず CPU のまま同じ処理で比べる。
  その後、同じ部品を GPU（wgpu）で描く版を足せる（未計測）。
- 同じ出力のテスト: `SyntheticPetTests` と `QualityPlaybackTests` のフレームを比べる。
- Mac への影響: なし（Mac は Metal で描く）。
- 完了条件: 出力が許す差の中で同じ、Windows 実機で表示と動きを確認、フレーム時間を記録。

### 段階2: キャラクター作りの画像処理（ArilsRigPortable 6,187行）

- **Mac も使う部分なので、ここから Mac アプリにも Rust が入る。** Xcode のビルドに静的ライブラリを組み込む作業が要る。
  Mac は主力製品なので、Rust を既定にするのは1回の Release で問題がないと確かめてから。
- 移す順（自分で完結しているものから）:
  1. `Bitmap` / `FloatPlane`（画像の入れ物）
  2. 被写体マスク（`SubjectMask`、`SubjectMaskRefinement`、`SubjectMaskFusion`、`SubjectCandidates`）
  3. パーツの切り出しと補修（`LayerFactory`、HoleFiller）
  4. 深度（`FaceAwareRibbonDepthEstimator` ほか）
  5. 検査（`PoseSweepValidation`、`RigIntegrityMetrics`）
  6. 顔の推定と配置（`AnimeFaceEstimator`、`FaceLayout`、`FaceLayoutReview`）、`BindingSynthesizer`
- `CoreGraphics` と `simd` に頼っている部分は、Rust 側に同じ計算を用意する。Vision / Core ML / ONNX は今のまま OS 側に残す。
- 速さ: 作成時間に直接効く。どれだけ速くなるかは未計測。
- 同じ出力のテスト: `ArilsRigTests` と `LayeredRiggingTests`、`PortableRiggingTests` の結果を比べる。保存される archive がバイト単位で同じことを確認する。

### 段階3: 動きと再生（ArilsCore 789 ＋ ArilsMotion 3,085 ＋ ArilsPlayer 1,688 行）

- 中身: 瞬き・視線・揺れ・口パク・変形の計算。ここまで来ると、Mac と Windows が動きの計算を1つの実装で共有する。
- 速さ: 1フレームの計算は軽いので、大きくは変わらない見込み。目的は実装を1つにすること。
- 注意: 毎フレーム呼ぶので、入力（音量、カーソル、時刻）をまとめて1回で渡し、パラメータの値をまとめて受け取る。
  `Accelerate`（口パクの音声解析）は Rust 側の実装に置き換える。
- 同じ出力のテスト: `ArilsMotionTests`、`ArilsCoreTests` と、同じ seed・同じ入力列で数秒分のパラメータの列を比べる。

### 段階4: 会話・設定・接続（CastorCore のうち OS に関係しない部分）

- 中身: 設定 JSON、翻訳カタログ、応答の行の解析、agent の取り決めの解析など。
- 速さ: ほぼ変わらない。両 OS で1つにしたい場合だけ行う。
- 通信そのもの（URLSession / WinHTTP）を Rust に移すかはこの段階で決める。移すなら crate が要るので、2章のルールに従う。

### 段階5: 画面をどうするか決める

段階4までで OS に関係しない処理がほぼ Rust になる。そこで、画面を Tauri などで1つにするか、今のまま OS ごとに持つかを決める。

## 5. 各段階の進め方

1. 移す前に、今の Swift 版で正解データと速さを記録する。
2. Rust 版を作り、Rust 単体テストで正解データと比べる。
3. Swift の包みを作り、同じ出力のテストを足す。Rust あり・なしの両方でテストする。
4. Mac と Windows の CI を通す（push の前に本人に確認）。
5. 実機で確認する（Windows は実機を持つ人の協力が要る）。
6. Rust を既定にしたまま1回 Release して問題がなければ、Swift 版を消すかを本人に確認する。消すまでは両方を残す。

## 6. 本人に決めてほしいこと

- 段階2で Mac アプリにも Rust を入れてよいか（Mac のビルドに Rust が必要になる）。
- Swift 版をいつ消すか（両方残すあいだは、直すときに2か所直す手間がある）。
- 外部の crate を使ってよい範囲（画像の読み込み、GPU の wgpu、通信など）。

## 7. 速くならないもの

- Mac の描画（Metal）と、ML（Core ML、ONNX Runtime、See-through）。計算の大半が GPU やモデルの中にあるため。
- 会話の待ち時間。大半は LM Studio / Ollama や外部の agent の中にある。

## 8. 進み具合（2026-11-29）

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
- テスト数（Mac、Rust あり）: Arils 160+75+6+22、Desktop 60。Swift だけ: Arils 146+69+6+21（Rust 比較テストを除く）。

まだのもの:
- 意図して Swift に残したもの（どれも数行の計算で、呼び出しの手間の方が大きい。中で使う部品は Rust を通る）:
  `BindingSynthesizer` のリグのひな形、`HeadDisocclusionEnvelope`（定数の角度の sin/cos がコンパイル時に畳まれる）、
  3D 整合性の `RenderProjectionContract.project` 呼び出し、`PoseSweepValidation` の上限の選択、`QualityTurnModel` /
  `QualityHybridTurnModel` / `QualityRegistrationLayout` の目標値と配置の計算（ばねは Rust）、Mac だけの Accelerate 版の口パク解析。
- Vision / Core ML / ONNX Runtime の呼び出しは計画どおり OS 側のまま。
- Windows 実機での表示・作成・GIF。Mac アプリは Rust を使わない（Xcode のビルドは Swift のまま。このブランチで Mac アプリの Debug ビルド成功を確認）。
- CI の Windows ジョブは「インストーラの ZIP 展開（日本語・空白・引用符のパス）」で落ちる。Rust を入れる前の元のコミット
  （`codex/fix-gif-share-window`、run 46218969928）でも同じ所で落ちるので、今回の変更とは別の既存の問題。テストの出力を
  バイトで読むようにしたので、次の実行で理由が読めるはず。
