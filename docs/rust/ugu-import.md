# 2.x `.ugu` schema 13 가져오기 대응표 (M5-18, 2026-10-11)

이 표는 2.1.0부터 저장한 **`.ugu` 스키마 13**을 3.x의 새 프로젝트로 가져올 때 적용한다. 이전 스키마는 2.2.13에서 먼저 다시 저장한다. 3.x에서는 원본을 덮어쓰지 않고 `.ugurugu`로 저장한다. [일반 사용 절차](../manual/ko/README.md#저장과-복구), [3.x 문서 스키마](adr-operations-and-format.md), [PSD 교환](../manual/ko/README.md#psd로-주고받기)은 별도로 설명한다.

[현재 가져오기 구현](../../crates/ugu-io/src/legacy.rs)과 [검증 사례](../../crates/ugu-io/src/legacy/tests.rs)를 기준으로 읽는다. 2.2.13 writer는 `src/io/serializer/DocumentJsonCodec.cpp`이고, reader는 `DocumentSerializer.cpp`와 `DocumentValidation.cpp`다. 3.x의 대응 자료형은 [문서](../../crates/ugu-core/src/document.rs), [편집 연산](../../crates/ugu-core/src/ops.rs), [공유 자원](../../crates/ugu-core/src/store.rs)에 있다.

## 1. 대응

가져오기 전에 원본 파일 크기(`FILE_BYTES`, 최대 128MiB), 스키마 버전(`schemaVersion`, 13), 알고리즘 버전(`algorithmVersion`, 3)을 검사한다. 변환한 뒤에는 3.x의 [`Document::validate`](../../crates/ugu-core/src/document.rs)로 문서와 자원을 검사한다.

| 2.2.13 (schema 13) | 3.x | 변환 |
|---|---|---|
| `canvas{width,height,background "#AARRGGBB"}` | `Document.canvas`, `background` | 배경은 ARGB를 straight `Rgba8([r,g,b,a])`로 바꾼다 |
| `animation{frames,fps,wobble,motion}` | `frames`, `frames_per_second`, 문서 `Wobble{amount, Motion}` | `poseCount`→`poses`, `brokenLine`→`broken`. 값 범위는 2.2.13 검사(`isValidMotionSettings`)와 같게 다시 검사 |
| `layers[]` 평면 배열 + `parentGroupId` | `Layer` 트리(paint/group) | 배열 순서를 지키고 id는 `LayerId(u32)`로 다시 매김. opacity·blend·visible·reference·name·clipToLayerBelow·`initialCanvasSize`는 1:1. 레이어 `wobble`+`motion` → `PaintLayer.wobble` |
| `activeLayerId` | 세션의 현재 레이어 | 문서에는 넣지 않음 |
| paint / erase 획 | `Store.strokes` + `Op::Paint` / `Op::Erase` | `points[[x,y,p]]`(p 기본 1), color, width, seed(10진 u64), brush 필드 1:1(범위는 `brush_in_range`가 2.2.13과 같음) |
| `clipMaskId`(Gray8) ∩ `visibilityClip` | 1bit `Mask` | 128 이상을 켬으로(2.2.13 `materializedVisibilityMask`와 같은 계산). (마스크, 사각형) 쌍마다 하나 |
| fill + `fillCoverageId` | `Op::Fill { coverage, color, antialias, clip, behind: false, pattern: None }` | 비트 배치가 같아 그대로 복사. 칠 규칙은 ADR 2절에서 이미 같게 옮김 |
| fill + `fillMaskId`(schema 5 얼린 채우기, Gray8) | 같은 `Op::Fill`(`behind: false`, `pattern: None`) | 128 이상을 비트로, antialias는 켬으로 고정(2.2.13은 이 경우 가장자리를 건너뛰지 않음) |
| image `{assetId, transform, sampling}` + `rasterAssets` | `Op::PlaceImage` + PNG 자산 | qCompress straight RGBA를 풀어 `import::from_rgba`로 PNG, id 다시 매김 |
| `pixelSelection{clearSource, drawDestination}` | `TransformSelection{keep_source}` / `ClearSelection` | (참,참)→keep_source=false, (거짓,참)→true, (참,거짓)→ClearSelection |
| QTransform 9개 | `Affine` 6개 | `[m11,m21,m31,m12,m22,m32]`. m13·m23≈0, m33≈1이 아니면 거절(2.2.13도 무효) |
| `reframe` canvas 모드 | `Crop{offset: contentOffset, size}` | 부호 같음 |
| `reframe` image 모드 | `Resample{size, sampling}` | |
| `compositeBoundary`(병합 경계) | `Op::Isolated(Section{ops, opacity 1, wobble: 레이어의 것})` | 첫 경계 앞은 그대로, 경계 사이 구간마다 section, 마지막 경계 뒤는 그대로. section의 wobble을 비우면 문서 wobble을 따르므로 레이어 값을 넣는다 |
| 문자 | 그대로(Fill + Paint 획) | 2.2.13도 확정 때 획으로 구움 |
| 버리는 것 | | 획·레이어 UUID, 그룹의 `initialCanvasSize`, fill·image·selection 획의 seed·brush, 마스크·자산의 원래 id(그림에 영향 없음) |

## 2. 옮길 수 없거나 확인이 필요한 경우와 처리 (판단 위임에 따라 정함)

| # | 경우 | 처리 | 이유 |
|---|---|---|---|
| 1 | procedural fill(coverage도 fillMask도 없는 fill, schema 4 이전에서 다시 저장된 파일) | **열지 않고 이유를 보임** | 매 프레임 그때의 레이어를 flood fill한다. 3.0에 이 표현이 없고(ADR "옮기지 않는다"), 한 프레임에서 얼리면 선이 움직일 때 모양이 달라져 조용한 변경이 된다 |
| 2 | 첫 병합 경계와 마지막 경계 사이에 있는 reframe | **열지 않고 이유를 보임** | 2.2.13은 끝난 구간에도 reframe을 적용하고, 3.0은 section 안 Crop·Resample을 막는다. section을 쪼개는 근사는 Resample에서 합성 순서가 바뀌어 화소가 달라진다 |
| 3 | 그룹 9단계 | **3.0 상한을 8 → 9단계로 올림** | 2.2.13은 0~8(9단계)까지 편집을 허용한다. 상한 하나 차이로 실제 파일을 거절하지 않는다 |
| 4 | 한 변이 16384를 넘는 래스터 자산 | 열지 않고 이유를 보임 | 2.2.13은 화소 수만 제한해 가능하지만 3.0 자산 상한을 넘는다. 줄여 넣으면 변형을 보정해야 하고 화소가 달라진다 |
| 5 | 3.0 저장 예산(128MiB, PNG 포함)을 넘는 문서 | 열지 않고 이유를 보임 | 경계에 걸린 문서만 해당한다 |
| 6 | `#AARRGGBB`·`#RRGGBB`가 아닌 색 문자열 | 열지 않고 이유를 보임 | writer는 항상 `#AARRGGBB`를 쓴다. 다른 형식은 손으로 고친 파일이다 |
| 7 | 좌표·굵기·브러시 값의 f64 → f32 | 받아들임 | 4096에서 약 0.0002px. fixture 렌더 비교의 허용치(M4 회귀와 같음)로 확인 |
| 8 | smooth 샘플링, clipToLayerBelow 규칙, Overlay 공식이 같은지 | fixture로 확인 | 이 조사에서는 코드만 보고 같다고 단정하지 않았다 |

## 3. fixture

저장소 루트에서 `cargo test -p ugu-io --locked --release --lib -- legacy::tests::`로 [스키마 13 예제](../../tests/fixtures/ugu13)를 읽는 시험을 실행한다. 아래의 2.x 렌더 비교와는 별개다.

- `tests/fixtures/ugu13`의 6개(`motion`·`fill`·`edit`·`depth`, 거절용 `procedural`·`reframe-in-section`, 각각 `.manifest.json` 포함)를 2.2.13 생성기(C++ 앱을 지운 `051a15e`의 부모에 있는 `tools/FixtureGenerator.cpp`, 실행 파일 `ugurugu_fixture_generator`)로 만들었다. 처음 생성기에 없던 fill, 자르기·리사이즈, 병합 경계, 레이어 모션, smooth·stepped·broken, reference, clip 마스크, ClearSelection·keep_source, legacy fillMask, procedural fill이 모두 들어 있다. procedural fill 예는 `.wagle`을 2.2.13에서 다시 저장하는 대신 생성기가 coverage 없는 fill을 직접 쓴다(2.2.13 serializer가 그대로 저장하고 연다).
- `examples/kimcozo_service.ugu`(실제 schema 13 파일, 레이어 7, paint 185, erase 14, fill 52, 선택 이동 2)는 **저장소에 없다.** 이 PC에만 있고 `.git/info/exclude`로 빠져 있다. 자동 시험은 쓰지 않으며, evidence.md 25절의 수동 비교에만 썼다.
- 프레임 비교: 생성기의 `frames` 명령이 2.2.13 정확 렌더로 모든 프레임을 PNG로 쓰고 `ugu-doc compare`가 3.0 가져오기 렌더와 비교한다. CI는 이 비교를 돌리지 않는다([backlog.md](backlog.md) B3-37). C++ 2.x는 더 유지하지 않으므로 fixture나 기준 프레임을 새로 만들려면 `051a15e^`의 소스로 생성기를 빌드한다.

## 4. 구현과 결과 (2026-10-11)

- `read.rs`의 `legacy()`가 JSON을 `Legacy::Json`으로 판별해 넘긴다. 시험은 `legacy/tests.rs`(3절 fixture 6개로 대응·거절·손상), 앱은 `files.rs`의 `a_2_2_13_project_opens_as_a_new_document_or_says_why_not`.
- 2절 표의 8번(smooth 샘플링, clipToLayerBelow, Overlay)은 렌더 비교로 같다고 확인했다(evidence.md 25절). 7번 f64 → f32는 차이로 드러나지 않았다.
- 2.2.13과 다르게 정한 것: 가져온 문서는 저장되지 않은 상태(닫으면 묻는다)이고 이름은 파일 이름이다(2.2.13 .wawa 가져오기와 같음). base64는 엄격히 읽는다(2.2.13 Qt는 잘못된 문자를 건너뜀; writer는 늘 표준 base64). 마스크·자산의 내용 해시 id는 다시 매기므로 검사하지 않는다.
