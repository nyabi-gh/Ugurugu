# 클립 스튜디오 페인트 방식 단축키 대조

2026-12-14 · Ugurugu 3.x · [사용 설명서로](README.md)

**클립 스튜디오 페인트 방식은 3.9.2의 기본 단축키입니다.** Ctrl+Alt+Shift+K로 단축키 설정을 열면 기본 단축키를 바꿀 수 있습니다. [기존 Ugurugu 방식과 비교](README.md#단축키)해 보세요. 직접 변경한 키는 보존되므로 현재 배정은 설정 → 단축키에서 확인하세요.

## 비교 기준

CELSYS의 [도구 단축키](https://help.clip-studio.com/ko-kr/manual_kr/780_shortcuts/도구_단축키.htm), [메뉴 단축키](https://help.clip-studio.com/ko-kr/manual_kr/780_shortcuts/메뉴_단축키.htm), [옵션](https://help.clip-studio.com/en-us/manual_en/780_shortcuts/Optional_Shortcuts.htm), [조작 중 수식키](https://help.clip-studio.com/en-us/manual_en/780_shortcuts/Shortcuts_usable_during_operation.htm)를 [기본 키와 별칭](../../../apps/ugurugu/src/shortcuts.rs), [명령 처리](../../../apps/ugurugu/src/ui/actions.rs)와 대조했다. 개인 설정이 없는 Windows 기준이다. macOS의 탭 전환은 양쪽 모두 Control을 쓰며 일반 명령은 ⌘와 ⌥를 사용한다. 실제 CLIP STUDIO PAINT 설치본과 각 키보드 배열에서의 입력은 시험하지 않았다.

## 먼저 알아둘 차이

| 조작 | CLIP STUDIO PAINT | Ugurugu에서의 결과 |
| --- | --- | --- |
| Ctrl+2 | 특수 자에 스냅(PRO/EX) | 기본 배정이 없다. |
| G | 채우기와 그라데이션 공유 | G를 반복해 두 도구를 전환한다. Shift+G는 그라데이션을 바로 고른다. |
| P / B | 펜·연필과 브러시 계열을 구분 | P는 펜·마커 계열, B는 에어브러시·스프레이 계열을 전환한다. |
| H | 손 도구 선택, 길게 누른 동안 임시 전환 가능 | 누르고 있는 동안 캔버스를 옮긴다. 다른 도구 키(E·I·M·G·J·K 등)도 길게 누르면 임시 전환된다. |
| K | 레이어 이동 | 정지화 모드에서는 키프레임 없이 레이어 그림을 이동하고 화살표(1px)·Shift+화살표(10px)로 미세 이동한다. 애니메이션 도구가 켜져 있으면 키프레임 포즈를 옮긴다. |
| Tab / F11 | Tab으로 팔레트 숨기기 | Tab은 키보드 포커스 이동용으로 예약되어 있어 팔레트 숨기기/보이기는 F11에 배정했다. |
| U / T | 각각 여러 도구가 공유 | 도형 / 텍스트만 고른다. |
| 오른쪽 회전 | 공식 표의 ^ | = 또는 Shift+6을 쓴다. 키보드 배열별 실물 확인이 필요하다. |
| 브러시 크기 드래그 | Ctrl+Alt+드래그 | Windows·Linux는 Ctrl+Alt, macOS는 Control+Option을 누르고 좌우로 끈다. Alt+오른쪽 드래그도 된다. |
| 대괄호 | 프리셋 크기 이동 | 크기를 줄이거나 늘린다. 수치 단계까지 같다고 보장하지 않는다. |

## 같은 명령에 쓸 수 있는 키

| 범위 | 공통 조작 |
| --- | --- |
| 그리기 | P 펜, B 브러시, J 색 혼합, E 지우개, M 선택(자유형·사각형·타원·다각형 반복 전환), W 자동 선택, G 채우기·그라데이션, I 스포이드(우클릭 임시 스포이드, 설정에서 변경 가능), X 메인/보조색 교환, C 투명색, Ctrl+Shift+O·P 농도 조절, Space+드래그 화면 이동, Alt+Space+드래그 축소 |
| 파일 | Ctrl+N 새로 만들기, Ctrl+O 열기(.ugurugu·.ugu·.psd), Ctrl+W 닫기, Ctrl+S 저장, Ctrl+Shift+S·Alt+Shift+S·Ctrl+Alt+S 다른 이름으로 저장, Ctrl+Q 종료 |
| 편집 | Ctrl+Z 취소, Ctrl+Y·Ctrl+Shift+Z 다시 실행, Ctrl+X·C·V 및 F2·F3·F4 잘라내기·복사·붙여넣기, Ctrl+U 색조·채도·명도 |
| 선택 | Ctrl+A 전체, Ctrl+D 해제, Ctrl+Shift+I·Shift+F7 반전, Ctrl+T 확대·축소·회전, Ctrl+Shift+T 자유 변형(Ctrl+모서리 드래그 포함) |
| 지우기·채우기 | Delete·Backspace에 Ctrl을 붙이거나 단독으로 지우기, Shift+Delete·Shift+Backspace 선택 밖 지우기, Alt+Delete·Alt+Backspace 채우기 |
| 레이어 | Ctrl+Shift+N 새 레이어, Ctrl+G 그룹, Ctrl+Shift+G 그룹 해제, Ctrl+E 아래 레이어와 병합, Ctrl+Shift+E 표시 레이어 결합, Alt+[ 또는 ] 아래·위 레이어 선택, Ctrl+Alt+G 아래 레이어에 클리핑, Ctrl+클릭 임시 이동(설정에서 변경 가능), Ctrl+Shift+클릭 레이어 선택 |
| 보기 | Ctrl+0 화면 맞춤, Ctrl+Alt+0 실제 크기, Ctrl+세미콜론 확대, Ctrl+빼기 축소, 빼기 왼쪽 회전 |
| 환경 | Ctrl+K 설정, Ctrl+Alt+Shift+K 단축키 설정, Ctrl+Tab 다음 탭, Ctrl+Shift+Tab 이전 탭, F1 도움말 |

## 비워 둔 키와 추가 키

- R 또는 /를 누른 채 끌면 화면을 회전하거나 확대·축소한다. 쉼표와 마침표는 도구 막대를 따라 이동한다. 0은 페인트 통과 자동 선택에서 복수 참조를 전환하고 Ctrl+[ 또는 Ctrl+]는 그리기 도구의 불투명도를 조절한다.
- O와 L은 기본 배정이 없다. 재생, 어니언 스킨, 이전·다음 프레임도 키가 비어 있어 필요하면 직접 지정한다.
- 반대로 Ctrl+J(복제), Ctrl+Shift+A(애니메이션 도구), F5~F8(패널), F11(패널 숨기기/보이기) 등은 위 공식 표에서 같은 기본 배정을 확인할 수 없어 Ugurugu 추가 키로 분류했다. 공식 표에 없는 키를 다른 제품에서도 비어 있다고 단정할 수 없다.
- PSD 내보내기, 캔버스 반전·90°/180° 회전, 레이어 마스크 추가·반전·활성화·삭제, 작업 내역·서브 뷰 패널은 기본 키가 비어 있으며 설정 → 단축키에서 원하는 키를 지정할 수 있다. 캔버스 우클릭과 Ctrl+클릭 동작은 설정 → 그리기 → 수식키 설정에서 바꿀 수 있다.

재현하려면 Ugurugu의 기존 개인 설정을 바꾸지 않고 저장소에서 `cargo test -p ugurugu --release --locked -- shortcuts:: ui::help`로 두 기본 키 세트와 도움말 표시를 검사할 수 있다. 이 테스트는 CELSYS의 문서 변경을 자동 추적하지 않는다.
