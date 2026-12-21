# ADR: 레이어 연산의 의미와 `.ugurugu` 파일 스키마 (M0 12일차)

2026-10-07에 확정한 첫 결정과 이후의 추가 사항을 함께 기록한다. 현재 소스의 **스키마와 렌더 리비전은 각각 1**이다. 새 기능이 필요한 문서는 [8절의 기능 이름](#8-키프레임애니메이션-폴더와-필수-기능)으로 구별한다. 3.11.0부터 이미지 우글거림을 저장하면 `image-wobble`이 필요하다. 그라데이션 재편집은 기존 `gradient` 연산을 사용한다.

실행 가능한 명세: `crates/ugu-core/src/ops.rs`(연산·병합 규칙), `crates/ugu-core/src/semantics.rs`(참조 평가기와 의미 시험). 실제 렌더러(Vello CPU)는 같은 입력에서 이 시험과 같은 결과를 내야 한다.

## 1. 배경

C++ 2.2.13은 획·지우개·채우기·이미지·선택 이동·캔버스 변경·병합 경계를 모두 `Stroke` 하나와 optional 필드로 표현한다(`src/document/Document.hpp`). 렌더는 레이어마다 이 목록을 순서대로 재생한다(`src/render/engine/LayerOperationReplay.cpp`). 3.x는 [스키마 13의 `.ugu`를 가져올 때](ugu-import.md) 이 목록을 연산별로 변환한다. 각 연산에 필요한 값만 enum에 담고, 같은 동작을 재현할 수 없는 경우에는 가져오기를 거절하고 이유를 알려 준다.

## 2. 결정: 레이어는 순서 있는 연산 목록이다

Paint 레이어의 프레임 f 결과 S(f)는 투명한 표면에서 시작해 연산을 순서대로 적용한 결과다. 각 연산은 앞선 연산의 결과에만 작용하고, 뒤에 오는 연산에는 작용하지 않는다. 재생과 GIF·애니메이션 WebP 내보내기는 프레임별로 획의 움직임을 평가한다. 정지 화면과 PNG·JPEG는 `RenderPlan::without_wobble`로 현재 프레임의 셀과 키 변환을 유지하고 획과 채색의 흔들림을 끈다.

| 연산 | 의미 | C++와의 관계 |
|---|---|---|
| `AlphaLock(bool)` | 이후에 칠할 때 기존 화소의 투명도를 보존할지 정한다. 아래 투명 픽셀 잠금 절 참조 | 없음 |
| `Paint { stroke, clip }` | 렌더 계획에 따라 원래 획 또는 움직인 획을 그린다. `clip`은 그릴 때 있던 선택 마스크 | `Paint` + `clipMask` |
| `Erase { stroke, clip }` | 지금까지의 결과에서 획 아래를 지운다. 뒤에 그린 획은 지우지 않는다 | `Erase`(DestinationOut) |
| `Blend { stroke, clip, mode, strength, stretch }` | 지금까지의 레이어 화소를 읽어 색을 섞거나(`Mix`) 흐리거나(`Blur`) 문지른다(`Smear`) | 없음(2026-12-14) |
| `Fill { coverage, color, antialias, clip, behind, pattern, follow }` | 저장한 마스크를 기준으로 칠한다. `follow`가 있으면 재생할 때 경계를 옮긴다. 프레임마다 영역을 다시 탐색하지 않는다 | 2.2.13의 `fillCoverage`(새 채우기는 이미 이 방식). 구형 procedural fill은 옮기지 않는다 |
| `PlaceImage { asset, transform, sampling }` | 자산을 변환해 지금까지의 결과 위에 그린다 | `Image` |
| `Gradient { fill, clip }` | 그라데이션 도구의 그라데이션(`ugu_core::gradient::GradientFill`)을 레이어 캔버스 전체에 계산해 지금까지의 결과 위에 덮는다(source-over), `clip` 안에서만. 전용 레이어도 페인트 레이어에 이 연산을 저장한다. 재편집은 작성 당시 투명 픽셀 잠금이 꺼져 있던 단일 그라데이션의 연산을 같은 위치에서 바꾸고 기존 `clip`을 유지한다. 별도 파일 형식이나 레이어 종류를 추가하지 않는다. 화소 격자에 고정되어 모션으로 움직이지 않는다(`a_gradient_lies_over_the_layer_within_its_clip_and_stays_put`, decisions.md 4절) | 없음(3.8.1) |
| `TransformSelection { mask, transform, sampling, keep_source }` | 선택된 화소에 아핀 변환을 적용한다. `keep_source`가 참이면 원래 위치에도 남긴다 | `PixelSelection`(clearSource·drawDestination) |
| `FreeTransform { mask, corners, sampling, keep_source }` | 선택의 경계 사각형을 네 점에 맞춰 투시 변형한다. 선택 내부의 빈 곳도 유지한다 | 없음(2026-12-14) |
| `ClearSelection { mask }` | 이 프레임의 지금까지 결과에서 마스크 부분을 지운다 | `PixelSelection`(drawDestination=false) |
| `Crop { offset, size }` | 캔버스 크기를 바꾸고 내용은 화소 그대로 offset만큼 옮긴다 | `Reframe`(Canvas) |
| `Resample { size, sampling }` | 지금까지의 내용을 새 크기로 리샘플한다 | `Reframe`(Image) |
| `OrientCanvas(orientation)` | 문서 캔버스 전체를 좌우·상하 반전하거나 90°/180° 회전한다(90° 회전 시 가로·세로 크기가 바뀜) | 없음(2026-12-14) |
| `Isolated(Section { ops, opacity, wobble })` | 안의 연산을 새 투명 표면에서 평가한 뒤 불투명도를 곱해 위에 그린다. 캔버스를 바꾸지 않는다 | payload 없는 `CompositeBoundary` 한 쌍을 대신한다 |

시험으로 고정한 의미:

- 지우개는 앞선 결과에만 작용한다(`an_eraser_reaches_only_what_came_before_it`).
- 선택 변형은 프레임마다 그 프레임의 결과를 옮긴다. 0프레임 래스터를 모든 프레임에 붙이지 않는다(`a_selection_transform_moves_each_frames_own_result`).
- `follow`가 없는 채우기의 coverage는 선이 움직여도 그대로다(`a_fill_keeps_its_coverage_while_lines_move`). 움직임을 기록하는 경우는 [채우기의 가장자리](#채우기의-가장자리)에서 다룬다.
- 자르기는 표시 영역 변경, 리사이즈는 앞선 내용의 변환이며, 뒤의 획은 바뀐 캔버스 좌표로 그린다(`a_crop_moves_the_canvas_and_a_resample_scales_what_came_before`).

### 선택과 자동 선택

선택 자체는 세션에 둔다. 선택을 이용한 연산을 적용하면 해당 연산에서 사용하는 마스크가 문서에 남는다. 획과 채우기는 `clip`, 일반·자유 변형은 `mask`, 삭제는 `ClearSelection`을 쓴다. 자동 선택과 채우기는 현재 프레임의 활성 레이어, 참조 레이어 또는 표시된 모든 레이어를 작업자에게 불변 사본으로 넘겨 영역을 구한다. 선을 따라 움직이는 채우기는 [채우기의 가장자리](#채우기의-가장자리)에 적은 참조 정보도 기록한다.

`FreeTransform`은 경계 사각형의 네 모서리와 원본 선택 마스크를 함께 쓴다. 선택 안의 구멍은 비워 둔다. 아핀 변형과 자유 변형에서 경계 바깥의 색을 끌어오지 않도록 한 규칙과 변경 전후 결과는 [측정 근거 163절](evidence.md#163-선택-경계와-레이어-편집psd-저장-2026-12-14)과 [미리보기와 확정 결과를 비교한 164절](evidence.md#164-통과-그룹-클리핑과-선택-변형-2026-12-14)에 있다.

새 자유 변형은 볼록한 사각형만 허용한다. 초기 3.10 개발판이 저장한 오목하거나 교차하는 사각형은 역행렬이 존재하면 그대로 읽는다. 이 경우에만 투영 지평선 양쪽을 모두 샘플링해 저장 당시의 결과를 재현한다. 파일 형식은 바뀌지 않는다.

### 레이어 마스크

페인트·그룹·필터 공통의 `LayerDto.mask`는 선택 필드다. `LayerMaskDto`는 `enabled`, `inverted`, `reveal_all`, `initial_size`, `ops`를 저장한다. [정의](../../crates/ugu-io/src/format.rs)와 [저장할 자원 수집](../../crates/ugu-io/src/write.rs)을 함께 본다.

- `initial_size`의 별도 표면을 만들고 `reveal_all`이 참이면 알파 255, 거짓이면 0에서 시작한다. 선택 영역으로 만들면 0에서 시작하고 선택 비트가 켜진 곳을 불투명하게 채우는 `Fill`을 넣는다.
- `ops`를 순서대로 평가한다. `inverted`이면 평가한 알파 `a` 대신 `255 - a`를 쓴다. `enabled`를 끄면 합성에 적용하지 않지만 마스크와 연산은 그대로 저장한다.
- 통과 그룹 자체가 클리핑 기준일 때는 [그룹의 합성 알파](evidence.md#164-통과-그룹-클리핑과-선택-변형-2026-12-14)에 마스크를 한 번 적용한다. 이 값은 렌더 중 계산하며 파일에 추가로 기록하지 않는다.
- `masks.bin`은 선택·칠 영역 등에 쓰는 비트 마스크 자원을 담는다. 레이어 마스크 자체는 `document.json`에 있고 그 연산이 참조하는 획·비트 마스크·이미지를 함께 저장한다.
- 마스크 편집 대상은 세션에만 둔다. 삭제나 실행 취소·다시 실행, 내역 이동으로 [대상 레이어나 마스크가 사라지면](evidence.md#레이어와-마스크) 마스크 편집을 끝낸다. 문서를 다시 열거나 마스크를 되살려도 이전 편집 대상을 복원하지 않는다.
- 마스크가 있으면 꺼 둔 상태에서도 `required`에 `layer-mask`를 넣는다. [PSD 내보내기](../manual/ko/README.md#psd로-주고받기)에서는 페인트와 그룹의 마스크를 현재 프레임의 픽셀 마스크로 바꾼다.

### 투명 픽셀 잠금

`{"op":"alpha_lock","enabled":true}` 이후의 획·채우기·그라데이션은 각 프레임에서 바로 아래 그림의 투명도를 보존한다. `false`는 그 뒤의 잠금만 푼다. 레이어와 병합 section은 각각 잠금이 꺼진 상태로 시작하고, 안쪽 section의 잠금은 밖으로 이어지지 않는다. 현재 편집 상태는 레이어 최상위의 마지막 `alpha_lock`이 정한다. 마지막 값이 꺼짐이어도 과거의 잠금 기록은 저장한다.

### 채우기의 가장자리

`fill.follow`가 없으면 저장한 영역이 고정된다. `outline`은 바로 다음 도형 윤곽 획으로 재생 프레임의 내부를 구한다. 페인트통의 `current`·`marked`·`visible`은 각각 현재 레이어의 앞선 획, 참조 표시가 있는 보이는 레이어, 보이는 레이어 전체에서 가까운 선 획의 변위로 저장한 영역의 경계를 옮긴다. 정지 화면에서는 모두 저장한 영역을 쓴다.

여러 레이어를 참조하는 새 채색은 `follow`에 `{"ranges":{"marked":true,"ink":[[2,0,12,57]]}}`처럼 기록한다. `marked`는 채우기 시점에 참조 레이어만 모았는지 여부를 남기며, 기록된 레이어는 나중에 참조 표시를 꺼도 계속 따른다. 애니메이션 폴더는 채운 프레임에 노출된 셀만 기록한다. 그 프레임에서 키프레임까지 반영한 불투명도가 0인 레이어와 그룹, 그 위에 클리핑된 레이어는 제외한다. 각 항목은 레이어 번호(자기 레이어는 `null`), 시작 순번, 끝 순번(미포함, `start < end`), 마지막 획의 시드다. 병합된 구간을 포함해 그린 순서대로 `Paint`를 0부터 센다. 예시는 레이어 2의 첫 12개 획을 참조하며, 마지막 시드가 57인지 확인한다. 병합할 때는 위쪽 레이어의 범위를 아래쪽 레이어의 획 수만큼 옮기고 참조를 함께 갱신한다. 참조할 선이 없으면 고정한다. 항목 수는 `ranges`가 `limits::LAYERS`, 이전 개발판의 `sources` 시드 목록이 `limits::OPERATIONS`로 제한된다(`DocumentError::FillMotion`). 이전 개발판의 `marked`·`visible`은 획 범위 제한 없이 읽는다.

`ugu-render/src/follow.rs`는 선을 그린 시점과 채운 시점의 좌표계를 맞춘다. 병합 때 고정 키를 옮겨 적은 전체 캔버스 이동은 해당 연산 앞의 그림에만 적용한다. 자르기 전후의 캔버스 경계를 모두 유지해 나중에 캔버스를 넓혀도 잘린 선이 채색을 움직이지 않도록 한다. 가로와 세로 배율이 다를 때는 채색 경계와 획의 거리를 펜의 원래 좌표계에서 판단한다. 부분 선택에서는 채색 경계의 각 점을 선택 당시의 좌표로 되돌려 마스크 안팎을 판정한다. 굵은 선의 가장자리만 옮겨도 이동한 부분과 남은 부분을 구분한다. 선택 삭제와 불투명하게 지운 부분은 앞선 획에서 제외한다. 도장처럼 찍히는 브러시는 선의 경계로 쓰지 않는다.

투명 픽셀 잠금 중에는 기존 그림 위에 색을 입히므로 다음의 대체·뒤에 깔기 규칙은 잠금이 꺼져 있을 때 적용한다.

3.3.0부터 `behind`가 켜진 채우기(선에서 멈추는 페인트통)는 coverage ∩ clip도 대체하지 않고 가장자리와 함께 `기존 + 색 × (1 − 기존 alpha)`로 뒤에 깐다. coverage는 만들 때 선 밑으로 가운데까지 넓힌다(decisions.md 4절). 파일은 `fill` 연산의 `behind: true`(켜졌을 때만 씀)와 manifest `required`의 `"fill-behind"`다.

`behind`를 끈 채우기는 M4-3에서 고정한 규칙(2.2.13 `applyFillStroke`와 같음)을 쓴다. coverage ∩ clip 안의 화소는 채우기 색(premultiplied)으로 **대체**한다(위에 덮어 그리지 않는다). `antialias`면 coverage 밖이면서 4-이웃 중 하나가 coverage 안인 화소 ∩ clip에 `기존 + 색 × (1 − 기존 alpha)`로 뒤에 깐다. 브러시 불투명도는 쓰지 않고 색의 alpha만 쓴다. 시험: `semantics::a_fill_replaces_what_it_covers_and_goes_behind_its_edge`(참조 평가기), `document::tests::a_fill_replaces_what_it_covers_and_goes_behind_its_edge`(렌더러, 덮은 화소는 바이트 단위로 같고 가장자리는 1단계 이내).

## 3. 병합과 결합

### 아래 레이어와 병합

[아래 레이어와 병합](../../crates/ugu-core/src/ops.rs)은 이웃한 두 페인트 레이어의 연산 순서와 각 레이어의 지우개 범위를 유지한다. 위를 A, 아래를 B라고 하자. 프레임마다 같은 자세를 만드는 키는 연산 끝의 전체 영역 변형에 반영하고 키의 불투명도는 레이어 불투명도에 곱한다. 그 결과를 각각 `ops`와 `opacity`로 적으면 다음과 같다.

- B의 유효 불투명도가 1이면 `B.ops + [Isolated(A.ops, A.opacity, A.wobble)]`를 쓴다.
- 그 외에는 `[Isolated(B.ops, B.opacity, B.wobble), Isolated(A.ops, A.opacity, A.wobble)]`를 쓴다. 이때 B의 투명 픽셀 잠금이 켜져 있으면 마지막에 `AlphaLock(true)`를 붙인다.
- 결과의 합성 모드는 일반, 불투명도는 1이며 B의 우글거림 설정을 쓴다. 결과에 별도 키를 남기지 않는다.

그래서 다음이 성립한다(시험 `merging_keeps_every_frame_and_each_eraser_in_its_own_layer`, `an_eraser_added_after_a_merge_reaches_both_layers`).

- 프레임별 그리기 순서와 우글거림을 유지한다. 합성 순서에 따른 반올림 차이가 생길 수 있어 앱은 우글거림을 뺀 현재 프레임을 병합 전후로 비교한다. 차이가 있으면 원본 대체와 취소 중 하나를 고른다.
- 병합 전 A의 지우개는 A 구간만 지운다.
- 병합 뒤에 추가한 지우개는 두 레이어의 합성 결과에 작용한다.

2.2.13은 두 레이어가 모두 불투명도 1이고 모션 설정이 같을 때만 병합을 허용했다. section이 불투명도와 wobble을 가지므로 3.0에서는 이 두 조건을 없앤다. section의 wobble이 `None`이면 레이어와 마찬가지로 문서의 wobble을 따른다.

계속 거절하는 경우(`MergeRefusal`, 시험 `merging_refuses_what_it_cannot_keep`):

| 거절 | 이유 |
|---|---|
| `Blend` | Normal이 아닌 합성 모드는 아래 레이어들과의 관계로 정의되므로, 레이어 안 구간으로 옮기면 모양이 바뀐다 |
| `Clipping` | 클리핑 관계가 바뀐다 |
| `Outline` | 외곽선이나 레이어 컬러를 합친 그림에 적용하면 대상이 달라진다 |
| `Mask` | 위나 아래에 있는 마스크를 잃거나 그 적용 대상이 바뀐다. 같은 이유로 마스크가 있는 그룹의 해제도 거절한다 |
| `CanvasEpoch` | A가 시작한 캔버스가 B가 끝난 캔버스와 다르다 |
| `CanvasChange` | A 안의 자르기·리사이즈가 B까지 움직인다. 불투명하지 않은 B의 자르기·리사이즈도 section 안에 들어가므로 거절한다 |
| `Animated` | 어느 레이어가 프레임마다 움직이거나, 둘이 애니메이션 폴더의 셀이거나, 키가 레이어를 한 자리에 두는데 그 레이어를 담은 그룹도 키로 움직인다. 병합 전에는 두 이동이 화소에서 한 번 읽히는데, 레이어의 이동을 구워 넣으면 두 번 적용된다 |

병합을 거듭하면 section이 중첩된다. 깊이는 문서 검증에서 16단계로 제한한다(`ugu_core::document::limits::SECTION_DEPTH`). 참조가 아니라 값으로 담으므로 순환은 생길 수 없다.

### 현재 프레임을 이미지로 결합

[표시·선택 레이어 결합](../../apps/ugurugu/src/canvas/merge.rs)은 우글거림을 뺀 현재 프레임을 렌더한다. 새 페인트 레이어에는 `PlaceImage` 하나(항등 변환, `Nearest`)를 넣는다. 합성 모드는 일반, 불투명도는 1이며 별도 키·마스크가 없다. 원본 대체는 대상 레이어를 제거하고, 복사본 결합은 원본을 남긴다. [결합 명령](../../crates/ugu-core/src/command.rs)은 같은 이미지 자산이 이미 있으면 재사용한다.

- **표시 레이어 복사본 결합**은 보이는 최상위 레이어 중 참조 레이어를 제외하고 합성해 문서 맨 위에 추가한다.
- **교체 위치**는 `raster_merge_position`에서 검사한다. 다른 부모 또는 중간에 끼어드는 보이는 형제(`Position`), 제거될 숨긴 레이어·참조 레이어·불투명도 0인 레이어(`Protected`), 클리핑하지 않은 레이어가 외부의 아래 그림을 읽는 합성·필터(`Backdrop`), 일부만 남는 클리핑 묶음(`Clipping`)을 거절한다. 잠금과 상위 그룹의 키·셀 조건도 검사한다.
- **선택한 레이어**는 공통 부모 안에서 합성한다. 결합 결과를 다시 트리에 넣었을 때 부모의 불투명도·마스크·합성이 한 번만 적용된다.
- **확인**은 교체로 움직임이 사라지거나 색이 바뀔 때 표시한다. 아래 그림이 남는 경우 [교체 전후의 실제 합성 결과](evidence.md#레이어와-마스크)를 원본 크기로 비교한다. 내보내기 결과가 같아도 참조 레이어 등으로 화면의 렌더 단계가 다르면 화면도 비교한다. 사용자는 복사본 결합, 원본 대체, 취소를 고른다. [현재 배경에서의 색 보정](decisions.md#4-편집레이어선택변형텍스트채우기)과 [배경 변경 후의 차이](evidence.md#163-선택-경계와-레이어-편집psd-저장-2026-12-14)를 구분한다.

## 4. 결정: `.ugurugu` 파일 스키마 1

계획 8.1절의 ZIP 컨테이너를 따른다. 확장자는 `.ugurugu`다. 2026-10-07에 `.ugu2`로 확정했다가, 2026-10-08 사용자 결정으로 바꿨다. "2"가 앱 2.x로 읽히고, 형식이 바뀌어도 확장자는 그대로 두고 schema로 구분하기 때문이다. 2.x의 `.ugu`와는 겹치지 않는다.

```text
manifest.json        {"format":"ugurugu-document","schema":1,"render_revision":1,
                      "document_id":"<uuid>","required":[]}
document.json        캔버스·배경·프레임 수·FPS·문서 wobble, 레이어 트리, 연산, 획·마스크·자산 표
strokes.bin          모든 획의 점 데이터
masks.bin            연산이 참조하는 비트 마스크 자원
images/<sha256>.png  래스터 자산 (RGBA8, straight alpha, 정규화한 PNG)
```

처음 안에는 선택 항목 `thumbnail.png`(파생 데이터)도 있었으나 구현하지 않았다. writer는 쓰지 않고, reader는 위 목록 밖의 항목을 손상으로 거절하므로 `thumbnail.png`가 든 파일도 열지 않는다(`crates/ugu-io/src/read.rs` `known_name`).

- **document.json**: 레이어는 아래부터 순서대로 배열하고, 그룹은 자식 레이어를 `group.children`에 같은 방식으로 담는다(처음 안의 `parent` id가 아니라 중첩). 연산은 `{"op":"paint","stroke":7,"clip":null}`처럼 태그를 붙인 객체이고, `isolated`는 `ops`를 중첩한다. `PlaceImage`의 태그는 `image`다. 획 표 항목은 `id, color("#rrggbbaa"), width, brush{...}, seed`다. seed는 JSON 숫자의 정밀도(2^53)를 넘으므로 16진 문자열로 둔다. 좌표는 문서 화소이며 viewport 상태는 저장하지 않는다.
- **strokes.bin**: `"UGS\0"`, u16 version=1, u16 flags=0, u32 획 수, 이어서 id 순으로 획마다 u32 id, u32 점 수, 점마다 f32 x, f32 y, f32 pressure. 모두 little-endian이다. Rust 구조체를 덤프하지 않고 이 순서로 직접 쓰고 읽는다. f32는 4096² 캔버스에서 약 0.0005px 정밀도라 충분하다.
- **masks.bin**: `"UGM\0"`, u16 version=1, u16 flags=0, u32 마스크 수, 이어서 id 순으로 마스크마다 u32 id, i32 left, top, width, height, 행마다 MSB가 왼쪽인 비트열(행 단위 byte padding, 남는 비트는 0). 2.2.13 `PackedMaskRegion`과 같은 배치다.
- **한 항목에 모으는 이유**: 처음에는 획마다 `strokes/<id>.bin` 항목을 두었다. 그러자 짧은 획 20,000개(fixture ④)의 저장이 646ms로 2.2.13(286ms)보다 느렸다. 원인은 데이터 양이 아니라 ZIP 항목마다 드는 고정 비용(로컬 헤더, Deflate 스트림 시작)이었다. 메모리로 인코딩만 해도 313ms가 걸렸다. 한 항목으로 모은 뒤 저장은 57ms, 열기는 226ms에서 25ms가 됐다(evidence.md 24절). 읽을 때는 레코드가 id 순으로 엄격히 증가하고 항목을 정확히 덮어야 하며, `document.json`의 획·마스크 표와 일대일로 맞아야 한다.
- **images**: 이름이 내용의 SHA-256이므로 같은 이미지를 여러 번 배치해도 한 번만 저장한다. PNG는 다시 압축하지 않고 ZIP에 stored로 넣는다. 나머지 항목은 Deflate(`zip` crate의 pure-Rust `zlib-rs` backend)로 넣는다.
- **읽기 검증**: 항목 수·이름 중복·경로(디렉터리 탈출 금지)·압축/해제 크기·실제 해제량 누계·이미지 화소 수·좌표 유한성·연산 수·section 깊이·id 참조를 제한하고 검사한다. manifest 선언값만 믿지 않는다. `schema`·`render_revision`이 모르는 값이거나 `required`에 모르는 기능이 있으면 거절한다. 구형 `.ugu`는 schema 13만 가져오기로 변환하고(2026-10-10, decisions.md 파일·형식·가져오기), 그 밖의 구형 파일은 "지원하지 않는 형식" 판별만 한다(scope.md 5절).
- **저장**: 쓰기 단계에서 `document.json` 64MiB·비압축 총량·자산 PNG·선언/실제 엔트리 수·파일 크기(`FILE_BYTES`)를 읽기와 같은 한도로 검사하고(`WriteError::TooLarge`), 같은 디렉터리의 임시 파일에 쓰고 검증·flush한 뒤 교체한다(계획 8.2절, PR #320). 작업자 스레드에서 직렬화한다.

## 5. 결과

- 연산 enum에 mode와 무관한 optional 조합이 없다. `TransformSelection`에 `drawDestination=false`가 섞이는 대신 `ClearSelection`이 따로 있다.
- 병합이 2.2.13보다 넓게 허용된다(불투명도·모션 차이).
- 채우기는 움직이지 않는다. 2.2.13의 새 채우기와 같은 모습이다.
- 이 ADR 때 남겼던 undo delta 형식(M1), 브러시·모션 필드(M2·M4), 문자 도구의 연산(M4. 적용 시 윤곽을 `Fill`과 `Paint`로 확정)은 각 단계에서 정했다. 파일에 더한 필드는 7절에 모았다.

## 6. 사용자 확인 (2026-10-07)

1. 파일 확장자는 `.ugurugu`로 한다.
2. 병합 조건 완화(불투명도·모션 차이가 있어도 병합 허용)를 3.0 동작으로 받아들인다.

## 7. ADR 뒤에 schema 1에 더한 것 (2026-10-12 정리)

3.0은 출시 전이라 schema 번호를 올리지 않고 schema 1을 제자리에서 넓혔다(decisions.md 파일·형식·가져오기). 그래서 이 사이의 개발 빌드가 저장한 파일은 열지 못할 수 있다. 3.0.0 출시부터는 schema 1을 고정하고, 바꾸려면 schema를 올리거나 `required`에 기능 이름을 넣는다(4절 읽기 검증). 필드 이름은 `crates/ugu-io/src/format.rs`에서 확인했다. 모든 JSON 구조체는 `deny_unknown_fields`라 모르는 필드가 있으면 열지 않는다.

`document.json`:

| 위치 | 필드 | 더한 때 | 내용 |
|---|---|---|---|
| 획 `brush` | `size_dynamics`, `wobble_scale` | M2 | 굵기 필압 0~1, 흔들림 배율 0~2 |
| 획 `brush` | `fade`, `taper_start`, `taper_end` | 3.6.0(`fade`), 2026-12-14(`taper_*`) | `fade`는 시작부터 가늘어져 끝나는 길이(0 초과 2000 이하 px), `taper_start`·`taper_end`는 시작·끝 테이퍼 길이. 0이면 쓰지 않는다 |
| 획 `brush` | `tip`의 `{"image": {"image", "angle", "follow"}}` | 3.7.2 | 이미지 팁(decisions.md 6절). `image`는 `images`의 한 항목(SHA-256)이고, 그 항목은 이 팁만 쓰여도 저장한다. `angle`은 시계 방향 0 이상 360 미만 도, `follow`는 획 방향을 더할지. `airbrush` 엔진에만 있고, 없는 이미지를 가리키면 읽지 않는다. 이 획이 있으면 manifest `required`에 `"image-tip"`을 넣는다(8절) |
| 획 `brush` | `engine`(`line`·`airbrush`·`spray`·`pixel`), `tip`(`round`·`square`), `opacity`, `flow`, `hardness`, `spacing`, `scatter`, `particle_size`, `density`, `opacity_dynamics`, `size_jitter`, `animated_jitter`, `antialias` | M4-6 | 2.2.13 `BrushSettings`의 모든 필드. `pixel`은 M5-16 픽셀 연필 |
| 문서·레이어·`isolated`의 `wobble` | `amount`, `style`(`classic`·`smooth`·`stepped`), `poses`, 선택 `classic_poses`(1~240, 없으면 매 프레임), `detail`, `linked`, `randomness`, `broken`, `break_amount`, `break_range` | M2(`style`), 3.9.1(`classic_poses`), M4-7(나머지) | 2.2.13 `MotionSettings`. `poses`는 1~60을 그대로 두고 렌더할 때 프레임 수로 줄인다 |
| 문서 | `pixel` | M6-17 | 문서 단위 픽셀 모드(decisions.md 픽셀 모드). 꺼져 있으면 쓰지 않으므로 그 파일의 바이트는 전과 같다. render revision은 그대로 |
| `ops`의 연산 | `{"op": "gradient", "shape", "from", "to", "stops", "quantize", "dither", "clip"}` | 3.8.1 | `shape`는 `linear`·`radial`, `from`·`to`는 1/256 px 정수 [x, y]로 각각 ±2^23 안, `stops`·`quantize`는 필터의 `gradient_map`과 같고, `dither`는 그 아홉에 `floyd_steinberg`·`atkinson`을 더한 것. `clip`은 마스크 id 또는 `null`. 이름은 manifest `required`의 `"gradient-op"`(8절) |
| `ops`의 연산 | `{"op": "blend", "stroke", "clip", "mode", "strength", "stretch"}`, `{"op": "orient_canvas", "orientation"}` | 2026-12-14 | 색 혼합 브러시(`mix`·`blur`·`smear`)와 문서 전체 반전·회전(`flip_horizontal`·`flip_vertical`·`rotate_cw90`·`rotate_ccw90`·`rotate180`). manifest `required`는 `"blend-stroke"`·`"orient-canvas"` |
| `ops`의 연산 | `{"op": "free_transform", "mask", "corners", "sampling", "keep_source"}` | 2026-12-14 | `corners`는 좌상·우상·우하·좌하 순으로 목적지 좌표 네 쌍을 담는다. manifest `required`에 `"free-transform"`을 넣는다. 아핀 변환은 `transform_selection`에 `transform`을 기록한다 |
| 획, `ops`의 `fill` | `pattern`: `{"width", "height", "rows"}` | 3.8.1 | 펜 획과 채우기가 칠하는 1비트 타일(decisions.md 4절). `width`·`height`는 1~8, `rows`는 `height`개의 행이고 행마다 왼쪽 화소가 최상위 비트이며 `width` 밖 비트는 0이다. 없으면 쓰지 않는다 |
| 레이어 | `mask` | 2026-12-14 | 비파괴 레이어 마스크(`enabled`, `inverted`, `reveal_all`, `initial_size`, `ops`). 페인트·그룹·필터 레이어 모두 선택 필드로 가지며, 있으면 manifest `required`에 `"layer-mask"`를 넣는다 |
| 레이어 | `filter` | 3.8.1, 2026-12-14 | `paint`·`group` 대신 둔다. `opacity`, `blend`, `clip_to_below`, `keys`(없으면 생략)와 `gradient_map`·`screentone`·`hue_saturation`·`brightness_contrast`·`level_correction`·`tone_curve`·`color_balance`·`gaussian_blur` 중 하나. 기본 둘은 `"filter-layer"`, 확장 여섯은 `"extended-filter"`(8절) |
| 문서 | `active_layer` | M6(2절 23) | 저장할 때 편집하던 페인트 레이어 id. 선택 필드이고, 열 때 페인트 레이어가 아니면 무시한다. 프레임은 저장하지 않는다(2.2.13과 같음). API는 `ugu_io::write_with`·`read_with`·`save_with` |

그 밖의 검증 한도(`ugu_core::document::limits`): 레이어 256개, 그룹 깊이 9단계(2.2.13 파일을 받으려고 8에서 올림, ugu-import.md 2절 3), 연산 20,000개, section 깊이 16단계, 캔버스 한 변 1~4096, 프레임 2~240(`limits::FRAMES`, 3.3.0부터이고 3.2 이하는 60). 저장소(`ugu_core::store`): mask는 0~4096 안, 이미지 화소 합 4096²×64. 읽기(`ugu_io::read::limits`): 획 20,000개, mask 40,000개, 이미지 20,000개, 파일 길이 약 223MiB.

`.ugurugu` 밖의 형식(앱, `apps/ugurugu/src`):

| 파일 | 머리 | 내용 |
|---|---|---|
| 복구 설명 `recovery\<창 폴더>\tab-<n>\<0·1>.json` (M5-6, 탭마다는 문서 탭) | `format: "ugurugu.recovery"`, `version: 1` | `sequence`, `name`, `path`, `time`, `canvas`, `layer`(M6에 더함, 활성 레이어). 문서는 같은 칸의 `<0·1>.ugurugu`이고 두 세대를 번갈아 쓴다. 창 폴더는 실행하는 동안 `lock` 파일로 잠근다. 탭 전의 3.0이 창 폴더에 바로 쓴 `<0·1>`도 읽는다. 기본 폴더는 Windows `%LOCALAPPDATA%\Ugurugu Data\3\recovery`, macOS `~/Library/Application Support/Ugurugu Data/3/recovery`, Linux `$XDG_STATE_HOME/ugurugu/3/recovery`(`XDG_STATE_HOME`의 기본은 `~/.local/state`)다(`recovery.rs`) |
| 설정 `<사용자 설정 폴더>/Ugurugu/3/settings.json`: Windows `%APPDATA%`, macOS `~/Library/Application Support`, Linux `$XDG_CONFIG_HOME`(없으면 `~/.config`)의 `ugurugu` (M5-3) | `format: "ugurugu.settings"`, `version: 1` | `language`, `accent`, `theme`(`dark`·`light`·`system`, 기본인 `dark`이면 쓰지 않음), `wobbleAnimation`, `pixelGrid`, `rightClickAction`(`eyedropper`·`pan`·`none`, 기본이면 생략), `ctrlClickAction`(`moveLayer`·`pickLayer`·`none`, 기본이면 생략), `defaultSaveFolder`, `exportSize`, `pixelExportScale`(픽셀 모드 내보내기의 정수 배, 1·2·4·8), `checkForUpdates`(끈 때만 씀), `tools`(도구 상태, 필압 켬·끔은 `tools.tablet.pressure`, 전역 필압 커브는 `tools.tablet.pressureCurve`, 빠른 획에서 보정을 줄이는 설정은 `tools.tablet.stabilizeBySpeed`(기본 끔), 색 혼합 브러시 설정은 `tools.blend`, 스포이드 추출 대상은 `tools.eyedropper.source`, 선택 펜 크기는 `tools.selection.penWidth`, 채우기 영역 확대/축소와 에워싸고 칠하기는 `tools.fill.areaScaling`·`tools.fill.encloseAndFill`, 펜·채우기의 패턴은 `tools.pattern`, `tools.gradient`, `tools.move.autoSelect`), `colorHistory`, `customPalette`(내 팔레트 색상 목록, 비면 생략), `gradients`(3.8.1, 사용자가 저장한 그라데이션 프리셋), `shortcutSet`(`"ugurugu"`, 기본인 클립 스튜디오 방식이면 생략), `shortcuts`(사용자가 바꾼 키와 비운 키), `panels`(도크 배치와 도구 순서 `toolOrder`. 개발 빌드에서 `singleColumn`이 true이면 한 열, false이거나 없으면 두 열. 3.11.2는 열 수를 무시하고 한 열로 표시), `window`(`left`·`top`·`right`·`bottom`·`maximized`), `myBrushes`(3.7.2, 내 브러시 목록과 `brush-tips\<sha256>.png`). 모르는 키는 지우지 않고 다시 쓴다. 여러 창은 `settings.json.lock`으로 차례를 지키고 바꾼 최상위 키만 덮어쓴다(decisions.md UI·단축키·번역). `settings.rs` |
| 도구 프리셋 `*.ugurugu-tools` (M5-10) | `format: "ugurugu.tools"`, `version: 1` | `tools`(설정의 `tools`와 같은 글, `tablet`과 내 브러시 참조 제외. 설정의 `myBrushes`와 저장한 `gradients` 목록도 담지 않음)와 `motion`(`amount`, `style`, `poses`, `classicPoses`(null이면 매 프레임), `detail`, `linked`, `randomness`, `broken`, `breakAmount`, `breakRange`). 1MiB 상한, 모르는 키는 무시하고 있는 값만 덮어쓴다. 2.2.13 `.wwpreset`은 읽지 않는다. `settings/preset.rs` |

## 8. 키프레임·애니메이션 폴더와 필수 기능

3.2.0은 schema 1에 선택 필드 둘을 더한다. 쓰지 않으면 생략해 3.1까지의 문서는 바이트가 그대로이고, 쓴 문서는 manifest `required`에 기능 이름을 넣어 3.1 이하가 "새 판에서 만든 파일"로 거절하게 한다(`deny_unknown_fields`만으로는 "손상된 파일"이 된다). 읽기는 `required`에 아는 이름(`ugu_io::format::FEATURES`)만 있을 때 연다. `render_revision`은 1 그대로다(키·셀 없는 문서의 화소는 바뀌지 않음). 필드 이름은 `crates/ugu-io/src/format.rs`, 의미는 `crates/ugu-core/src/keys.rs`와 decisions.md 4절 "키프레임과 애니메이션 폴더"다.

| 위치 | 필드 | `required` | 내용 |
|---|---|---|---|
| `paint`·`group`·`filter` | `keys` | `"keys"` | `pivot`(문서 px [x, y]), `keys`(프레임 순): `frame`(0 ≤ frame < 문서 프레임 수, 프레임마다 하나), `offset`(px, ±32767), `rotation`(도, 시계 방향, ±3600), `scale`(0.05~20), `flip`(켜졌을 때만 씀), `opacity`(0~1, 레이어 불투명도에 곱함, 1이면 쓰지 않음, 3.3.0), `ease`(`linear`·`smooth`·`hold`, 이 키에서 다음 키까지) |
| `group` | `cels` | `"cels"` | 애니메이션 폴더의 노출표(프레임 순): `frame`, `cel`(그 그룹의 바로 아래 자식 id, `null`은 빈 프레임). 다음 노출 전까지 유지, 첫 노출 전 프레임은 마지막 노출 |

3.3.0은 같은 방식으로 기능 이름 셋을 더했다(`ugu_io::write`의 `required`가 쓰는 문서를 보고 넣는다). 3.6.0이 `brush-fade`와 `layer-outline`을, 3.7.2가 `layer-lock`과 `image-tip`을, 3.8.1이 `filter-layer`·`gradient-op`·`pattern`을 더했다. 3.9.1은 `classic-poses`·`moving-fill`·`alpha-lock`을 추가했다. 3.9.2에서 `layer-color`를 추가했고, 3.10.0([PR #290](https://github.com/nyabi-gh/Ugurugu/pull/290))에서 `extended-blend`·`extended-filter`·`blend-stroke`·`free-transform`·`brush-taper`·`orient-canvas`·`layer-mask` 7종을 더해 총 23개(`FEATURES`)가 됐다.

[읽기](../../crates/ugu-io/src/read.rs)는 알 수 없는 필수 기능과 지원하지 않는 렌더 리비전을 거절한다. [쓰기](../../crates/ugu-io/src/write.rs)는 실제로 저장할 레이어와 연산, 사용하는 획을 조사한다. 앱의 버전 문자열이나 단축키 방식만으로 파일 호환성을 판정할 수 없다.

| `required` | 넣는 때 | 그 이름을 모르는 판이 읽으면(`format.rs` 주석) |
|---|---|---|
| `"frames"` | 프레임 수가 60을 넘을 때(`limits::FRAMES_BEFORE_3_3`) | 3.2 이하가 읽는 것보다 프레임이 많다 |
| `"key-opacity"` | 어떤 키의 `opacity`가 1이 아닐 때 | 레이어가 서서히 사라지는 것을 빼고 읽는다 |
| `"fill-behind"` | `fill` 연산 하나라도 `behind: true`일 때(그룹·병합 section 안 포함) | 채우기를 선 뒤가 아니라 위에 덮어 그린다 |
| `"brush-fade"` | 저장되는 획 하나라도 `brush.fade`가 0보다 클 때 | 획을 줄이지도 끊지도 않고 끝까지 그린다 |
| `"layer-color"` | 그룹 안을 포함해 페인트 레이어에 `layer_color`가 있을 때. 검정과 흰색에 대응하는 RGB 배열 두 개를 순서대로 저장한다(채널당 0~255) | 3.9.1 이하는 이 효과를 지원하지 않아 열기를 거부한다 |
| `"layer-outline"` | 페인트 레이어 하나라도 `outline`이 있을 때(그룹 안 포함). 필드는 `{ width: 1~250, color: "#rrggbbaa" }` | 외곽선을 빼고 그린다 |
| `"layer-lock"` | 레이어 하나라도 `locked: true`일 때(그룹 안 포함) | 3.7.1 이하는 모르는 필드라 손상된 파일로 본다 |
| `"image-wobble"` | 문서·페인트 레이어·병합 구간의 `wobble.image`가 있을 때. `style`은 `hand`, `jelly`, `squirm`, `tremble`, `wave` 중 하나이고 `include_strokes`와 `pin_edges`는 불리언이다. 필드가 없으면 기존 획만 움직인다 | 3.10.3 이하에서는 이 설정을 읽을 수 없다 |
| `"image-tip"` | 저장되는 획 하나라도 `tip`이 `image`일 때 | 3.7.1 이하는 모르는 값이라 손상된 파일로 본다 |
| `"filter-layer"` | 레이어 하나라도 `filter`일 때(그룹 안 포함) | 3.7 이하는 모르는 필드라 손상된 파일로 본다 |
| `"gradient-op"` | `gradient` 연산이 하나라도 있을 때(그룹·병합 section 안 포함) | 3.7 이하는 모르는 연산이라 손상된 파일로 본다 |
| `"alpha-lock"` | 병합 section을 포함해 `alpha_lock` 연산이 있을 때 | 3.8.4 이하는 잠긴 동안 칠한 색을 원래 투명도에 맞춰 합성하지 못한다 |
| `"moving-fill"` | 병합 section을 포함해 `fill.follow`가 있을 때 | 3.8.4 이하는 재생 중 채우기의 경계를 옮기지 못한다 |
| `"classic-poses"` | 문서·레이어·병합 section 중 하나라도 `classic_poses`를 저장할 때 | 3.8.4 이하는 별도 선 모양 수를 읽지 못한다 |
| `"pattern"` | 저장되는 획이나 `fill` 연산(그룹·병합 section 안 포함) 하나라도 `pattern`이 있을 때 | 3.7 이하는 모르는 필드라 손상된 파일로 본다 |
| `"extended-blend"` | 기존 4종(`Normal`·`Multiply`·`Screen`·`Overlay`) 이외의 합성 모드(`Add`·`Darken`·`ColorBurn`·`LinearBurn`·`Lighten`·`ColorDodge`·`AddGlow`·`SoftLight`·`HardLight`·`Hue`·`Saturation`·`Color`·`Luminosity`·`Through`)를 쓸 때 | 3.9.2 이하는 모르는 합성 모드라 열기를 거부한다 |
| `"extended-filter"` | `hue_saturation`·`brightness_contrast`·`level_correction`·`tone_curve`·`color_balance`·`gaussian_blur` 필터 레이어가 있을 때 | 3.9.2 이하는 모르는 필터라 열기를 거부한다 |
| `"blend-stroke"` | `blend` 연산이 하나라도 있을 때 | 3.9.2 이하는 모르는 연산이라 열기를 거부한다 |
| `"free-transform"` | `free_transform` 연산이 하나라도 있을 때 | 3.9.2 이하는 이 필수 기능을 몰라 열기를 거부한다 |
| `"brush-taper"` | 저장되는 획에 `taper_start` 또는 `taper_end`가 0보다 클 때 | 3.9.2 이하는 이 필수 기능을 몰라 열기를 거부한다 |
| `"orient-canvas"` | `orient_canvas` 연산이 하나라도 있을 때 | 3.9.2 이하는 이 필수 기능을 몰라 열기를 거부한다 |
| `"layer-mask"` | 레이어(페인트·그룹·필터) 하나라도 `mask`를 가질 때 | 3.9.2 이하는 이 필수 기능을 몰라 열기를 거부한다 |

키가 있는 레이어의 화소는 그 프레임의 자세를 중심에 대해 크기·반전 → 회전 → 이동 순으로 적용한 위치에 그린다. 그룹의 키는 안의 레이어마다 자기 키 뒤에 곱한다(그룹 결과를 재샘플하지 않음). 검증 위반은 `DocumentError::Animation`이다.
