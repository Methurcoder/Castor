# 部位で動く 2.5D キャラ（iGPU 版）の設計メモ

2026-12-11。状態: (b) Core ML に決定（ユーザー、12/11）。Windows は同じ処理を ONNX Runtime で動かす（同）。
最初の段階（分解と、③ の補修への利用、Setup の部品）を実装済み。下の「6. 実装したこと」を参照。

## 決まっていること（ユーザーの決定、12/11）

- GA の 3D は「部位で動く 2.5D キャラ」: 絵を部位に分け、部位ごとの奥行きで Castor のキャラを動かす。
- 分解に使うのは 3D ラボの iGPU 版だけ。本家 See-through の重み（約 9.5GB）と MLX は入れない。
- リグの仕組みに手を入れるので、GA に収まらない可能性があることは承知のうえ。

## iGPU 版の中身（3D ラボ、別リポジトリ）

| 段 | 中身 | 大きさ | 入出力 |
|---|---|---|---|
| キャンバス | 人物の枠 +2%、長辺 1024、64 の倍数（See-through の ST_RECT=1 と同じ） | — | 絵 → キャンバス |
| 1段目・体 | 蒸留した生徒（ONNX） | 73MB | (1,4,384,192) → 13 部位 RGBA |
| 1段目・頭 | 蒸留した生徒（ONNX）。体の `head` の枠から切り出し | 44MB | (1,4,192,192) → 11 部位 RGBA |
| 2段目 | Refiner（256 タイル、factor 4、空のタイルは飛ばす） | 1.6MB | (1,12,256,256) → RGBA |
| 仕上げ | 見えている色は元の絵から取る（描く順の透けぐあいで混ぜる） | — | — |

24 部位（`BODY_TAGS` 13 + `HEAD_TAGS` 11）、重なり順はラボの `DRAW_ORDER`。See-through との部位の一致は
重み付き IoU 約 0.82。深度はまだ無い（部位ごとの決め打ち）。深度モデルは別の会話で蒸留する予定
（「絵 + 24 部位の alpha → 24 部位の深度」、384×192、CPU 100ms 前後の見込み）。

## 1. どう動かすか: Helper（Python）か、本体の Core ML か

### 測ったこと（開発検査、Apple M5・32GB、Python から呼んだ時間）

| | 今のラボ（onnxruntime CPU） | Core ML（GPU、fp32） |
|---|---|---|
| 体の生徒 | 91ms | 31ms |
| 頭の生徒 | 31ms | 10ms |
| Refiner 1 タイル | 70.8ms | 16.7ms |
| 1 枚（Refiner 56 タイル） | 3.3〜3.8 秒（Refiner が約 8 割） | 約 1 秒の見込み（前後の処理は未計測） |

- 生徒は PyTorch のチェックポイントから Core ML に変換できた（coremltools の `int` 変換に小さな手当てが要る）。
  fp32 は ONNX と数値が一致（最大差 0.0000）。
- fp16 は大きさが半分（体 34MB・頭 20MB・Refiner 0.8MB）。ただし Refiner の fp16 を Neural Engine で動かすと
  最大差 0.59 で崩れる（GPU なら 0.007）。fp16 を使うなら GPU に固定する。実際の絵での一致はまだ見ていない。
- 入力は乱数での一致の確認。実際の絵での一致（部位の IoU・色）は実装のときに確かめる。Intel Mac は手元に無く未確認。

### 比べる

| 観点 | (a) Python + onnxruntime の Helper .app | (b) Core ML で本体の Swift が動かす |
|---|---|---|
| 大きさ | Python・onnxruntime・numpy・Pillow で約 100〜150MB ＋ モデル 119MB | モデルだけ。fp32 約 110MB、fp16 約 55MB |
| 速さ | CPU 3〜4 秒。起動のたびに onefile の展開とモデルの読み込み | 約 1 秒の見込み（GPU）。アプリ内で読み込み済みなら待ちなし |
| Intel Mac | arm64 と x86_64 を別々に作る必要。onnxruntime 1.31 の x86_64 版の有無は要確認 | 同じ .mlmodelc が Intel でも動く（CPU/GPU）。Intel の Float16 は既存と同じ注意 |
| 配布 | 2 つ目のアプリ。起動・停止・ポート 8124 の管理と「起動していません」の状態が残る | データだけの任意部品（感情モデルと同じ形）。起動するものが無い |
| 署名・公証 | Python の中の dylib を全部署名・公証。Gatekeeper の案内が増える | 署名するコードは増えない（モデルはデータ） |
| Windows | 同じ Python を Windows 用に梱包 | 同じ ONNX を既存の COnnxRuntime で動かせる（Arils の `InferenceModel` が Mac=Core ML / Windows=ONNX Runtime の前例） |
| 作る手間 | 小さい（`igpu.py` をほぼそのまま使える） | 前後の処理（キャンバス・頭の切り出し・タイル・色の取り込み、約 300 行）を Swift に移す |
| ラボの改良への追従 | ONNX を差し替えるだけ | 書き出しの台本を流し直す（機械的） |

### 推薦: (b) Core ML で本体が動かす

- Castor には同じ形の前例が既にある: アニメの人物切り抜き（ISNet）と顔の推定は、`Arils/Tools/*/export_coreml.py` で
  書き出した Core ML を本体で動かし、Windows は同じ処理を ONNX Runtime で動かしている。部位の分解もこれに並べる。
- 起動の管理・ポート・Python の署名が要らない。「補助ツールが起動していません」という状態そのものが無くなる。
- 速さ（約 1 秒）なら作成の待ち時間にほぼ影響しない。
- (a) が勝るのは作る手間だけ。今の Helper 台本（`seethrough_server.py`、MLX の本家用）は GA では使わない。

### 置き場所: 任意部品（データだけ）

- 生徒は See-through の出力から蒸留したもので、See-through のモデルの利用制限（Open RAIL 系）を引き継ぐ可能性が高い
  （下の「ライセンス」）。本体に同梱せず、Setup の「3D化（任意）」で取得する部品にして、取得前に利用制限を見せる。
  本体のライセンス表記はきれいなまま保てる。
- 形は感情モデルと同じ: `~/Library/Application Support/Castor/Versions/CastorHelpers/<部品名>` の選ばれた版、
  または `~/Library/Application Support/Castor/Models/<部品名>`、開発用に環境変数で指すフォルダ。
- 中身: `parts.json`（部位の名前・描く順・入力の大きさ・版）、`PartsBody.mlmodelc`、`PartsHead.mlmodelc`、
  `PartsRefiner.mlmodelc`、ライセンス。Windows は同じ名前の `.onnx`。
- Setup に今ある `DesktopHelperComponent.seeThrough`（CastorSeeThrough.app、別のチェックアウトで未コミット）は、
  データだけの部品に変える（`isApp` を false、要件を「Apple Silicon・8GB」から外す）。名前・保存キーは変えない。

## 2. Castor のキャラとしての保存と描画

### 今の仕組みにそのまま入る

- 保存形式 `AvatarArchive`（`AvatarRig` ＋ 部位ごとの PNG）は、部位の数が自由で、部位ごとに
  - 親（目と口は頭に、頭は体に乗る）、描く順（`zOrder`）、
  - メッシュの頂点ごとの奥行き（`DeformableMesh.depths`、旧データは 0 として読む）、
  - 3D の回転（`rotate3D`、v2 の奥行きリグで使用中）
  を持てる。Metal の描画と Windows の CPU 描画（`PetPlayback`）はこの文書を読んで描くだけなので、
  **新しい保存形式も新しい描画も要らない**。部位で作ったキャラは「部位の多い Standard のリグ」になる。
- 旧データは何も変わらない（移し替えなし）。新しいキャラを古い版の Castor で開いても、知っている部位の種類
  （`PartKind`）だけを使うので読める見込み（実装のときに確かめる）。

### GA での部位の組み方（最小）

24 部位をそのまま 24 枚にせず、動き方が同じものをまとめる。まばたき・口パクは今の Arils の目と口の部位を使い続ける
（See-through の目の部位にはまぶたを閉じる仕組みが無いため）。

| リグの部位 | 中身（See-through の部位） | 親 | 奥行き（決め打ち） |
|---|---|---|---|
| 後ろ髪 `hairBack` | back hair | 頭 | 奥（−） |
| 翼・しっぽ（あれば）`accessory` | wings, tail | 体 | 奥（−） |
| 体 `body` | legwear, footwear, bottomwear, topwear, handwear, neckwear, objects を描く順に重ねたもの | — | 0 付近 |
| 首 | neck | 体 | 少し手前 |
| 頭 `head` | head（体の段）, face, ears, earwear, nose ＋ 今の目・口の穴埋め | 体 | 手前 |
| 目・口 | 今の Arils の部位のまま | 頭 | 頭より少し手前 |
| 前髪・髪飾り `hairFront` | front hair, headwear, eyewear | 頭 | いちばん手前 |

- 隠れていた所（首の後ろ、後ろ髪の頭に隠れた所）は、補修（今の標準の塗り）ではなく部位の絵そのものが出る。
- 奥行きの決め打ちはラボの `DEPTH`（例: 後ろ髪 −0.08、首 0.03、顔 0.11、前髪 0.15、キャンバスの幅に対する割合）を
  画素の奥行きに直して、部位の頂点に一定の値で入れる。顔だけはゆるい丸み（今の v2 と同じ）を足す。
- 深度モデルが来たら、部位ごとの深度の絵から頂点ごとの奥行きを入れるだけ（保存形式は同じ）。
- 動かせる範囲（`validatedPoseLimits`）は今の姿勢の検査（`PoseSweepValidation`）で決める。隠れた所が絵になるので、
  今より広く回せる見込み。
- Quality（正面＋横顔）: Quality の正面も同じ `AvatarArchive` なので、正面だけ部位のリグにできる。GA では Standard を先にする。

### 作成画面（4 ステップ）での位置

- ③「作成」の「See-through で描き足す（ベータ）」を、iGPU 版が入っていれば押せるようにする（Helper の確認は不要になる）。
  最初の段階では今の契約（絵＋マスク → 同じ大きさの絵）のまま、マスクの所を頭以外の部位で塗る（今の Helper 台本の
  `repair` と同じ考え方）。次の段階で、部位をそのままリグの部位にする（上の表）。
- 表示の名前は、部品が入っていれば「See-through で部位に分ける」（12/12）。出典の表記が決まってから見直す。

## 3. GA に入れる最小の範囲と、後回し

### GA の最小

1. 部位の分解（Core ML、本体内）と、その部品の取得（Setup・データだけ）。
2. ③ で選んだときに、上の表の 7 種類の部位でリグを組み、決め打ちの奥行きで動かす。
3. 失敗したとき・部品が無いときは、今の標準のリグに戻る（今の fallback を保つ）。
4. Mac の Standard。Intel Mac で動くことの確認。

### 後回し

- 深度モデル（12/12 以降、別の会話）。来たら頂点の奥行きに入れる。
- 24 部位を全部ばらばらに動かすこと、腕・手の関節（分割と関節が要る）。
- Quality の横顔との組み合わせ。
- 背景の切り抜きはラボの ONNX ではなく、Castor に既にある Core ML の切り抜きを使う（新しく入れない）。
- 本家 See-through（MLX、約 9.5GB）と今の Helper 台本は GA に入れない。

## 4. 配布の前に確かめること（ライセンス）

- **生徒（体・頭）**: See-through の出力から蒸留したもの。CreativeML Open RAIL 系のライセンスは「出力を使って同じ働きを
  させるために作ったモデル（蒸留を含む）」を派生物として扱い、利用制限の引き継ぎ（同じ制限を利用条件に入れる、
  ライセンスの写しを付ける、変更したことを示す）を求める。See-through の重み（seethroughv0.0.2_layerdiff3d）の
  ライセンス本文で、派生物の定義と求められることを確かめる。
- **Refiner**: 3D ラボの試作（3 キャラで学習）。学習に使った絵の出典と、作った人の了承・ライセンスを確かめる。
  色だけ学習し直した版に替わる場合は、その版について確かめる。
- **生徒の学習に使った絵**: `alfredplpl/anime-with-caption-cc0`（CC0 と表記）から選んだ 1600 枚＋残り。データセットの
  カードで CC0 の根拠と、生成画像なら生成したモデルの条件を確かめる。選別に使った YOLO11n-pose（AGPL-3.0）は
  配布物に入らないことを確かめる。
- **教師の出力**: 生徒の正解は See-through が作った部位。上の RAIL の確認に含まれる。
- **深度モデル（来たら）**: 教師の Marigold（seethroughv0.0.1_marigold、Open RAIL++-M 系）から蒸留するので、同じ確認。
- **背景の切り抜き**: Castor 既存の ISNet（Apache-2.0）を使うので追加なし。
- 確かめた結果は `THIRD_PARTY_NOTICES.md`、部品の中のライセンス、Setup の取得前の案内に反映する。

## 5. 同意をもらったあとの最初の実装（完了の目安）

1. 書き出しの台本 `Arils/Tools/PartDecomposerModels/export_coreml.py`: ラボのチェックポイント（パスは引数）から
   体・頭・Refiner の Core ML と `parts.json` を作る。実際の絵 1 枚で ONNX との一致を測る。重みは Git に入れない。
2. Swift の分解 `PartDecomposer`（Arils の新しい target）: キャンバス・生徒・頭の切り出し・Refiner のタイル・
   色の取り込みを `igpu.py` から移す。モデルは `InferenceModel`（Mac は Core ML）で呼ぶ。
3. 開発用の確かめ: 1 枚の絵 → 24 部位の PNG。ラボの Python の結果と部位ごとの IoU を比べる。
4. Castor: 部品のフォルダを探す（環境変数 → Setup の導入先 → Application Support）。見つかれば ③ の選択肢を押せるようにし、
   補修を本体内の分解で行う。

完了の目安: ローカルで 1 枚の絵から 24 部位が出て、作成画面が部品を認識して ③ の選択肢が押せる。push・配布はしない。
部位をリグの部位にする（2 の表）のは、その次。

## 6. 実装したこと（12/11、ローカルのコミットのみ・push なし）

| 場所 | 内容 |
|---|---|
| `Arils/Tools/PartDecomposerModels/export_coreml.py` | ラボのチェックポイント → `PartsBody/PartsHead/PartsRefiner` の `.mlmodelc` と `.onnx`、`parts.json`。fp32。重みは Git に入れない |
| `Arils/Sources/ArilsPartInference/` | `PartDecomposer`（`igpu.py` の移植、Pillow と同じ拡大縮小）、`PartModelFiles`（部品を探す）、`PartBacking`（頭の後ろの補修）、Core ML の読み込み |
| `Arils/Tools/ArilsParts`（`arils-parts`） | 開発用: 1 枚の絵 → 24 部位の PNG と `parts.json`、`--repair` で補修の見本 |
| Mac `Castor/Castor/Image Rigging/PartRepair.swift` ほか | 部品があれば ③ の「See-through で描き足す」が押せる（Helper もメモリ条件も不要）。補修は本体内の分解。失敗したら標準の補修 |
| Windows `CastorDesktop/Sources/PetRuntime/PartRepair.swift` ほか | 同じ分解を ONNX Runtime で。作成画面に「隠れた部分の補修」の選択肢（部品があるときだけ表示） |
| Setup（Mac・Windows）、`prepare-castor-release.py --see-through` | 「3D化（任意・ベータ）」の取得・修復・削除。取得前に大きさと利用制限を表示。ライセンス本文（`scripts/seethrough_licenses/REQUIRED`）が無いと梱包しない |

部品の置き場所（どちらも Setup が書く受領書 `.CastorInstaller/CurrentInstall.json` で版を選ぶ）:
Mac `~/Library/Application Support/Castor/Versions/CastorHelpers/SeeThrough`（サンドボックスの読み取り例外を追加）、
Windows `%LOCALAPPDATA%\Programs\Castor\CastorHelpers\SeeThrough`。開発中は環境変数 `CASTOR_SEETHROUGH_PARTS`。

### 測ったこと（開発検査、Apple M5・32GB、別の作業が GPU を使っている中での値）

- ラボの `igpu.py` との一致（ラボの 2 枚）: 2 枚とも 24 部位すべて同じ（部位の重なりの一致 1.0、タイル数も同じ）。
  12/12 までは縦長の 1 枚が 0.992 だった。原因は Pillow の拡大縮小の順番（高さの縮みが幅の縮みの 2 倍を超えると
  縦を先に計算し、8 bit に丸めてから横へ進む）で、Swift は常に横が先だった。直して一致した。
- 時間: Swift・Core ML で 1 枚 2.1〜2.9 秒（Refiner のタイルをまとめて渡す。1 枚ずつなら 3.4 秒）。同じ条件で
  `igpu.py` は 5.2〜5.9 秒。ピークのメモリは約 1.3〜1.7GB（タイルをまとめるぶん増える。`refinerBatch = 1` で減らせる）。
- Windows の経路（ONNX Runtime 1.31、Mac の CPU で代わりに確認）: `pet-rig --see-through` で体の層の頭の後ろが
  部位の色で塗られることを確認。1 枚 約 6 秒。

### まだ確かめていないこと

- 実機の GUI: Castor の作成画面で ③ を選んでキャラを作るところ、Setup で実際に取得するところ（配布物がまだ無い）。
- Intel Mac、Windows の実機、メモリ 8GB の Mac。
- 補修の見た目: 今の段階は「頭の後ろを部位の色で塗る」だけで、標準の補修との差は控えめ。部位をそのままリグの部位に
  する次の段階（2 の表）で効いてくる。

## 7. 深度の受け皿（12/12、別の部品として入れ替えられる形）

深度モデルは 3D化（部位）とは別の任意部品 `Depth` にした。深度だけを差し替えられ、部位のモデルを取り直さずに済む。
ライセンス（Marigold 由来の Open RAIL++-M）も部位とは別に同梱する。すでに配った Setup は `Depth` を知らないので
表示しないだけで、3D化の更新は止まらない。

- **どちらでも動く**: `PartDepth.estimator(selection:files:loadModel:)` が、深度部品が入っていて読み込めれば
  モデル（`PartDepthModel`）、無い・合わない・読めないときは決まった奥行き（`FixedPartDepth`）を返す。
  `.fixed` を選べば部品があっても決まった奥行きを使う。答えの形（`PartDepthMap`: 部位ごとの平均と、モデルなら画素ごとの値）は同じ。
- **決まった奥行き**: ラボの部位ごとの中央値（`lab/depth_model/baselines.npz`、学習用の絵 1,779 枚すべて、12/12 の d1 の時点）を既定値にした。
  深度部品の `depth.json` が `fixed` を持てば、そちらを優先する。
- **モデルの入力**: ラボの `lab/depth_model/DESIGN.md` の形（元の絵 RGBA ＋ 24 部位の粗い alpha、384×192、出力 23 部位、
  0 = 手前）。`PartDecomposer.decompose(..., keepsDepthInput: true)` のときだけ、Refiner の前の粗い alpha を
  `prep.py` と同じ作り方（面積平均・8 bit に丸め）で残す。普段の分解は何も変わらない。
- **部位のモデルとの組み合わせ**: `depth.json` の `inputTags`（部位の名前と順番）と大きさが、入っている部位のモデルと
  違えば使わない（決まった奥行きに戻る）。部位のモデルを学習し直したら、深度も作り直す必要がある。
- **書き出し**: `Arils/Tools/PartDecomposerModels/export_depth.py`（`.mlmodelc`・`.onnx`・`depth.json`）。
  `--untrained` は配線の確認用で、`prepare-castor-release.py --depth` は受け付けない。
- **配布**: Setup（Mac・Windows）に「3D化の深度」の取得・修復・削除、取得前に利用制限を表示。
  `scripts/depth_licenses/REQUIRED` の本文が無いと梱包しない。Mac のサンドボックスに `Depth` の読み取り例外を追加。
- **読み込み**: Mac は `PartDepth.installedOrFixed(parts:)`（Core ML）、Windows は `PortablePartRepair.depthEstimator()`（ONNX Runtime）。
  開発中は環境変数 `CASTOR_DEPTH_MODEL`、`arils-parts ... --depth DIR` か `--fixed-depth` で確かめられる。

確かめたこと（開発検査、M5）:
- 学習前の深度モデルで配線を確認（Core ML と ONNX の差 0）。
- 学習済みの d1（ラボ `lab/depth_model/runs/d1/best.pt`、成績は `lab/depth_model/DESIGN.md` の「結果（d1）」）を
  `export_depth.py --depth best.pt --fixed baselines.npz` で書き出した。Core ML と ONNX の差 0、ラボが書き出した ONNX とも差 0。
- 深度の比べ方: ラボの `igpu.py` の `stage3()`（ラボの ONNX、キャンバスへ双線形で戻す）と、Swift の `canvasPlane`。
  ラボの 2 枚とラボの切り抜き 4 枚の計 6 枚で、部位の中（alpha > 0.5）の差は 0.5〜2.1/255。部位の外の縁では
  1 枚だけ最大 11.6/255（使わない所）。部位ごとの平均の差は 0.005 以下。
- 時間: 深度は 1 枚 0.06〜0.17 秒（Core ML、GPU）。部位の分解と合わせて 1 枚 1〜2.4 秒。
- 前後の並び（ラボの 1 枚）: 前髪 0.19 → 目 → 顔 0.53 → 首・服 0.7 → 後ろ髪 0.80 → 脚・靴 0.85。ラボの報告どおり
  脚と靴を少し奥に置く傾向がある。

まだのこと: 深度をリグの奥行きに使うこと（部位をリグの部位にする段階と一緒）、作成画面・Setup の深度の選択肢の
実機確認、ライセンス本文の確認と配置（`scripts/depth_licenses/REQUIRED`。置くまで梱包できない）。

## 8. 部位で動かす（12/12、首振りの 2.5D）

背景: 実機で「See-through で描き足す」と標準の差が分からなかった。部位を後ろの穴埋めにしか使っておらず、
動き方が標準と同じだったため。③ の選択肢は、部品が入っていれば「See-through で部位に分ける」になり、
次のことをする（2 枚の絵を使う Quality には入れない）。

- **標準のキャラはそのまま**: 体・首の継ぎ目・頭・目・口の層、まばたき・口パク・揺れ、保存形式は変えない。
  新しい部位は既存の種類（`hairFront`・`hairBack`）と既存の変形（`warpKeyform`）だけで書くので、
  古い Castor でも読める。
- **前髪（帽子を含む）と後ろ髪を別の層に**: `hairFrontParts`（頭の子、目より手前）と `hairBackParts`
  （体の子、いちばん奥）。標準の層からは髪の分を抜き、その下にあった部位の色（前髪の下の額、肩の後ろの服）で
  埋める。体の層の「頭の後ろ」は、標準の補修（髪のぼかし）をやめ、部位が頭の後ろに置くもの（首・服）だけにする。
  後ろ髪は頭の近くでは頭と一緒に回り（`headFollowKeyforms`、横髪の追従と同じ）、肩から下は体に残る。
- **奥行きでずらす**: 頭とその子の層（前髪・顔・目・口）と、後ろ髪の頭と一緒に回る所だけ、首の左右・上下（`angleX`・`angleY`）に合わせて、各頂点を
  「顔の奥行きとの差（±0.3 で止める）× 重み × 0.07 × キャンバスの幅」だけずらす（縦は 0.6 倍）。
  重みは頭まわり 1、首 0.6、襟 0.4、他 0.2。ラボの「追いかける」表示（`app.js` の `glDraw`）と同じ値。
  奥行きは深度モデル（無ければ決まった奥行き）の、その頂点のまわりに見えている部位の値。
  体と首の継ぎ目はずらさない（12/12 実機確認のあと）。アプリでは体が頭より遅れてばねで回るので、
  頭の角度に合わせて体をずらすと、お腹で上下が分かれ、層ごとに時差があるように見えた。
- **隠れた所の色**: 部位が隠れた所に予想した色は、覆っている物の色に寄りがち（顔の後ろの後ろ髪が肌色、
  あごの下の首に頬の赤み）。各部位の隠れた所は、同じ部位の見えている所の色を広くぼかして使う。
  見えている所は元の絵の色をそのまま使う。前髪の下の肌などの予想は、見えている肌の近く（キャンバスの高さの約 2%）
  までだけ使い、その先は透明にして奥の後ろ髪を見せる。
- **髪の重さ**: 前髪・後ろ髪の層は、標準の帯より大きく遅く揺れる（毛先の最大の振れは頭の幅の前髪 4.5%・後ろ髪 11%、
  ばねは前髪 1.35 Hz・後ろ髪 0.8 Hz で、減衰を小さく、首の動きに強く引かれる）。標準のキャラの揺れは変えない。
- **作成の流れ**: 隠れた所の補修で分けた部位をそのまま使う（分解は 1 回）。Mac は `AutoRigPipeline` の
  `layerRefiner`（`PartRepairInpainter`）、Windows は `LayeredRigging`。どこかで失敗したら標準のキャラのまま。

確かめたこと（開発検査、M5。Windows と同じ ONNX の経路を `pet-rig` で Mac 上で動かし、`pet-rig --frames` で
キャラが許す首の角度の端・半分・上下を描いた。部品はラボの r2、深度は d1）:
- ラボの 2 枚と切り抜き 1 枚で、前髪・顔・後ろ髪・体が別々の量で動く。前髪と後ろ髪のずれは最大で約 10〜17 画素
  （絵の幅 1,024 の約 1〜1.7%）。
- 正面（角度 0）の絵は標準とほぼ同じ（色の差の平均 0.1〜0.2/255、目で分かる差は細い縁の画素の約 0.2%）。
- 1 枚の作成は約 5 秒（顔の推定・分解・深度・層づくりを含む）。

弱いところ:
- 首を端まで回すと、隠れていた所（予想した所）が少しぼやけて見える。前髪の外の細いはね毛の線は、部位が
  髪と認めきれず、頭の層に残る。
- 首の上下は、キャラごとの許す範囲が小さい（多くは ±6°）ので、上下のずれはわずか。

- 「首の可動域を広げる（BETA）」で ±30° まで回すと、部位版は額から上に肌の筋、首の横に肌色の塊、頬の外に暗い髪の色が
  出る（f70、12/12）。標準のキャラも ±30° では髪の縁がにじむ。頭の下の予想（前髪の下・頭の後ろ）が ±20° までしか
  もたない。髪の下を暗い髪の色で埋める案は ±20° でほぼ変わらず、±30° も直らなかったので入れていない。

まだのこと: 実機（作成画面からの作成と表示）、Windows 実機、手足（骨格はラボで別に考える）。

### 撫でたときと、首に合わせた体の動き（12/12、全部のキャラ）

実機で「撫でても髪が重さを感じない」「頭だけ動いて体が動かないのが変」と言われたので、動きの層を直した。
標準のキャラにも効く。保存形式（パラメータの名前）は変えない。

- **髪が下に垂れる**: 首を傾けると（`angleZ`）、髪の揺れの止まる位置が傾きの側にずれる（後ろ髪 0.06・前髪 0.03 / 度、
  `SwaySimulator.gravity`）。頭は回っても、毛先は下に戻ろうとして揺れる。撫でたときの髪へのはずみも 0.45 → 0.7 に強めた。
- **体が少しついてくる**: 頭が向いた側へ、体が少し遅れて足元から傾く（`GazeLayer.bodyLean`、首を向けきって約 1.5°、
  ばね 0.45 Hz）。撫でて頭が傾くと、体も少し傾く（頭の傾きの約 1 割の角度、`PettingLayer`）。足元は動かない。
  首の可動域を広げたときの体の回り方は前と同じ（その上に足す）。

確かめたこと（開発検査）: `pet-rig --pet` で、頭の横に置いたカーソルが頭の上を 3 往復して離れる 4.5 秒を描いた（f70）。
撫でている間の肩の動きの幅は 46 → 70 画素、ポニーテールの動きの幅は 21 → 28 画素。

## 他の作業との関係

- 作成画面の See-through まわり（`CreationSteps.swift`・`ImageRiggingView.swift` の読み込み中の表示、Setup の
  `DesktopHelperComponent.seeThrough`、`seethrough_server.py`）は、別のチェックアウト（`claude/creation-steps-v1.1`）に
  未コミットで残っている。この作業はそれに触れず、新しいファイルに分けて、既存の画面には小さなつなぎだけを入れた。
  合わせるときにぶつかる所: Setup の `DesktopHelperComponent.seeThrough`（あちらは補助アプリ、こちらはデータだけ。
  同じ名前 `SeeThrough` なので、こちらの意味にそろえる）と、Setup の 3D化の文面（あちらは 8GB のモデルの案内）。
  作成画面は、部品があれば Helper の確認を飛ばすので、Helper の経路は残しても動く。
