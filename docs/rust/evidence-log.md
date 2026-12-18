# 3.x 지난 측정·확인 기록

지난 출시, 뒤에 바뀐 시제품·중간 상태, PR·Windows Sandbox 확인 기록을 [evidence.md](evidence.md)에서 나눴다. 원래 `## N.` 절 번호는 그대로다. 여기서 말하는 공통 환경과 측정 방법은 evidence.md에 있다. 전체 문서의 길잡이는 [문서 안내](../README.md)다.

## 3.11.2 출시 확인

2026-12-18 [PR #330](https://github.com/nyabi-gh/Ugurugu/pull/330)을 fast-forward로 병합했다. `main`에서 검사한 [`cb03fef7`](https://github.com/nyabi-gh/Ugurugu/commit/cb03fef7333a27b6bbc40d31de9f3df94296dc11)에 [v3.11.2](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.11.2) 태그를 붙였다. [변경 사항](../../release-notes/3.11.2.en.md)

| 단계 | 확인 결과 |
| --- | --- |
| 로컬 macOS arm64 | 작업자 8개, Metal 필수로 창을 열지 않는 시험과 문서 시험을 실행했다. 디버그와 릴리스에서 각각 1,510개 통과, 20개 기본 제외. 네이티브 파일 대화상자와 실물 펜 조작은 로컬에서 확인하지 않았다. 릴리스 빌드와 태그 대상 커밋에서 새 Cargo 홈으로 실행한 `cargo deny --locked check advisories`가 통과했다. |
| [PR 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/50284323666)와 [main 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/50285537527) | Windows·macOS·Linux 시험과 패키지 검사를 포함해 각각 11개 작업이 통과했다. |
| [배포](https://github.com/nyabi-gh/Ugurugu/actions/runs/50286734045) | 소스 확인, 세 플랫폼의 패키지 제작과 검사, GitHub 게시까지 5개 작업이 통과했다. macOS 앱과 디스크 이미지의 서명·공증을 포함한다. |
| 다운로드 | GitHub 최신 릴리스가 3.11.2였고 한국어·영어·일본어 README의 설치 링크 9개가 모두 공개 주소와 일치했다. Windows x64 설치 파일, macOS arm64 DMG, Linux x64 AppImage를 공개 주소에서 내려받아 각각 바이트 수와 SHA-256을 GitHub 메타데이터와 대조했다. |
| [자동 업데이트](https://github.com/nyabi-gh/Ugurugu/releases/tag/updates) | `releases.win-x64.json`, `releases.osx-arm64.json`, `releases.linux-x64.json`의 3.11.2 전체 패키지 파일명·바이트 수·SHA-256이 GitHub 메타데이터와 일치했다. 세 패키지를 공개 주소에서 내려받아 크기와 SHA-256도 확인했다. 실기기에서 이전 버전을 업데이트하는 과정은 확인하지 않았다. |

## 3.11.1 출시 확인

2026-12-17 [PR #324](https://github.com/nyabi-gh/Ugurugu/pull/324)를 GitHub에서 리베이스 병합하고, PR과 파일 내용이 같은 [`bfdae973`](https://github.com/nyabi-gh/Ugurugu/commit/bfdae9733641e09815d5d94302b645bf503eb208)에 [v3.11.1](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.11.1) 태그를 붙였다. [변경 사항](../../release-notes/3.11.1.en.md)

| 단계 | 확인 결과 |
| --- | --- |
| 로컬 macOS arm64 | 작업자 8개, Metal 필수로 디버그와 릴리스에서 각각 1,463개 통과, 20개 기본 제외. 네이티브 파일 대화상자 시험과 실물 펜 조작은 로컬에서 하지 않았다. 릴리스 빌드와 태그 대상 커밋에서 새 Cargo 홈으로 실행한 `cargo deny --locked check advisories` 통과 |
| [PR 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49962058413)와 [main 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49973522174) | Windows·macOS·Linux 시험과 패키지 검사를 포함해 각각 11개 작업 통과 |
| [정식 배포](https://github.com/nyabi-gh/Ugurugu/actions/runs/49974561501) | 소스 확인, Windows·macOS·Linux 패키지 제작과 검사, GitHub 게시까지 5개 작업 통과. macOS 서명과 공증 포함 |
| 다운로드 | GitHub 최신 정식판이 3.11.1이고 한국어·영어·일본어 README의 설치 링크가 Windows x64 설치 파일, macOS arm64 DMG, Linux x64 AppImage의 공개 주소와 일치했다. |
| [자동 업데이트](https://github.com/nyabi-gh/Ugurugu/releases/tag/updates) | `releases.win-x64.json`, `releases.osx-arm64.json`, `releases.linux-x64.json`의 3.11.1 전체 패키지 파일명·바이트 수·SHA-256이 GitHub 메타데이터와 일치했다. 실제 기기에서 이전 버전의 업데이트 설치는 확인하지 않았다. |

## 3.11.0 출시 확인

2026-12-16 [PR #312](https://github.com/nyabi-gh/Ugurugu/pull/312)를 병합하고 [`56488b2f`](https://github.com/nyabi-gh/Ugurugu/commit/56488b2ff5903bd62cee14ce018ceaaa0043ac15)에 [v3.11.0](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.11.0) 태그를 붙였다. [변경 사항](../../release-notes/3.11.0.en.md) · [출시 당시 설명서](https://github.com/nyabi-gh/Ugurugu/blob/v3.11.0/docs/manual/ko/README.md)

| 단계 | 확인 결과 |
| --- | --- |
| 로컬 macOS | 작업자 8개로 디버그와 릴리스 전체 시험에서 각각 1,320개 통과, 16개 제외. 릴리스 빌드와 태그 대상 커밋의 새 Cargo 홈에서 실행한 `cargo deny --locked check advisories` 통과 |
| [PR 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49699834040)와 [main 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49700849130) | Windows·macOS·Linux 시험과 패키지 검사를 포함해 각각 11개 작업 통과 |
| [정식 배포](https://github.com/nyabi-gh/Ugurugu/actions/runs/49701844713) | Windows 설치·실행·제거, macOS 서명·공증, Linux 패키지 제작과 GitHub 게시를 포함한 5개 작업 통과 |
| 다운로드 | 최신 정식판이 3.11.0이고 한국어·영어·일본어 README의 설치 링크가 Windows x64 설치 파일, macOS arm64 DMG, Linux x64 AppImage의 공개 주소와 일치했다. |
| [자동 업데이트](https://github.com/nyabi-gh/Ugurugu/releases/tag/updates) | `releases.win-x64.json`, `releases.osx-arm64.json`, `releases.linux-x64.json`의 3.11.0 항목과 GitHub 패키지 메타데이터의 파일명·바이트 수·SHA-256이 일치했다. |

## 3.10.3 출시 확인

2026-12-15 [PR #309](https://github.com/nyabi-gh/Ugurugu/pull/309)를 병합하고 [`ef56102a`](https://github.com/nyabi-gh/Ugurugu/commit/ef56102abd1b22e3f2f1fe8c3123490683f000c4)에 [v3.10.3](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.10.3) 태그를 붙였다. [변경 사항](../../release-notes/3.10.3.en.md) · [출시 당시 설명서](https://github.com/nyabi-gh/Ugurugu/blob/v3.10.3/docs/manual/ko/README.md)

| 단계 | 확인 결과 |
| --- | --- |
| 로컬 macOS | 작업자 8개로 디버그와 릴리스 전체 시험에서 각각 1,308개 통과, 16개 제외. 릴리스 빌드와 태그 대상 커밋의 새 Cargo 홈에서 실행한 `cargo deny --locked check advisories` 통과 |
| [PR 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49491872547)와 [main 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49492883900) | Windows·macOS·Linux 시험과 패키지 검사를 포함해 각각 11개 작업 통과 |
| [정식 배포](https://github.com/nyabi-gh/Ugurugu/actions/runs/49493788366) | Windows 설치·실행·제거, macOS 서명·공증, Linux 패키지 제작과 GitHub 게시를 포함한 5개 작업 통과 |
| 다운로드 | 최신 정식판이 3.10.3이고 한국어·영어·일본어 README의 설치 링크가 Windows x64 설치 파일, macOS arm64 DMG, Linux x64 AppImage의 공개 주소와 일치했다. |
| [자동 업데이트](https://github.com/nyabi-gh/Ugurugu/releases/tag/updates) | `releases.win-x64.json`, `releases.osx-arm64.json`, `releases.linux-x64.json`의 3.10.3 항목과 GitHub 패키지 메타데이터의 파일명·바이트 수·SHA-256이 일치했다. |

## 3.10.2 출시 확인

2026-12-15 [PR #305](https://github.com/nyabi-gh/Ugurugu/pull/305)를 병합하고 [`337a2b58`](https://github.com/nyabi-gh/Ugurugu/commit/337a2b58166f278d4779b6c66c6e26df42007ef4)에 [v3.10.2](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.10.2) 태그를 붙였다. [변경 사항](../../release-notes/3.10.2.en.md) · [출시 당시 설명서](https://github.com/nyabi-gh/Ugurugu/blob/v3.10.2/docs/manual/ko/README.md)

| 단계 | 확인 결과 |
| --- | --- |
| 로컬 macOS | 작업자 8개로 디버그와 릴리스 전체 시험에서 각각 1,305개 통과, 16개 제외. 릴리스 빌드와 태그 대상 커밋의 새 Cargo 홈에서 실행한 `cargo deny --locked check advisories` 통과 |
| [PR 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49479992087)와 [main 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49481097804) | Windows·macOS·Linux 시험과 패키지 검사를 포함해 각각 11개 작업 통과 |
| [정식 배포](https://github.com/nyabi-gh/Ugurugu/actions/runs/49482061876) | Windows 설치·실행·제거, macOS 서명·공증, Linux 패키지 제작과 GitHub 게시를 포함한 5개 작업 통과 |
| 다운로드 | 최신 정식판이 3.10.2이고 한국어·영어·일본어 README의 설치 링크가 Windows x64 설치 파일, macOS arm64 DMG, Linux x64 AppImage의 공개 주소와 일치했다. |
| [자동 업데이트](https://github.com/nyabi-gh/Ugurugu/releases/tag/updates) | `releases.win-x64.json`, `releases.osx-arm64.json`, `releases.linux-x64.json`의 3.10.2 항목과 GitHub 패키지 메타데이터의 파일명·바이트 수·SHA-256이 일치했다. |

## 3.10.1 출시 확인

2026-12-15 [작업 공간 변경](https://github.com/nyabi-gh/Ugurugu/pull/300)과 [설정·도움말 개선](https://github.com/nyabi-gh/Ugurugu/pull/301)을 포함한 [출시 PR #302](https://github.com/nyabi-gh/Ugurugu/pull/302)의 커밋 [`d5fc3ae3`](https://github.com/nyabi-gh/Ugurugu/commit/d5fc3ae3ebd3d91ce227d94dbb8ef277042103e2)에 [v3.10.1](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.10.1) 태그를 붙였다. [변경 사항](../../release-notes/3.10.1.en.md) · [출시 당시 설명서](https://github.com/nyabi-gh/Ugurugu/blob/v3.10.1/docs/manual/ko/README.md)

| 단계 | 확인 결과 |
| --- | --- |
| 로컬 macOS | 작업자 8개로 `cargo test --workspace --locked`와 릴리스 빌드 시험을 실행했다. 각각 1,287개 통과, 16개 제외. 태그 대상 커밋에서 새 Cargo 홈으로 `cargo deny --locked check advisories` 통과 |
| [PR 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49459861828)와 [main 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49460863379) | 각각 11개 작업 통과. Windows·macOS·Linux 테스트 및 패키지 검사 포함 |
| [정식 배포](https://github.com/nyabi-gh/Ugurugu/actions/runs/49462737526) | Windows 설치·실행·제거, macOS Developer ID 서명·공증, macOS와 Linux 패키지 실행, GitHub 게시 성공 |
| 다운로드 | 최신 정식판의 Windows x64 설치 파일, macOS arm64 DMG, Linux x64 AppImage 주소가 한국어·영어·일본어 README의 링크와 모두 일치했다. |
| [자동 업데이트](https://github.com/nyabi-gh/Ugurugu/releases/tag/updates) | `releases.win-x64.json`, `releases.osx-arm64.json`, `releases.linux-x64.json`의 3.10.1 항목에서 파일명과 크기, SHA-256을 GitHub에 게시한 각 패키지의 메타데이터와 대조했다. |

[작업 공간 시험](#3100-이후-작업-공간-검증)에 이어 설정 탭 다섯 개와 레이어 도움말을 한국어 어두운 테마로 메모리에서 렌더링했다. 단축키 탭에 포커스를 둔 채 정보 탭 위에 포인터를 올렸을 때 테두리가 가려지지 않는지 확인했다. 기존 설치본의 실제 자동 업데이트와 [펜·터치 장치 검사](backlog.md#2-열린-gate)는 이번 검증에 포함하지 않았다.

## 3.10.0 이후 작업 공간 검증

2026-12-15 macOS에서 [개발판 커밋 `35457183`](https://github.com/nyabi-gh/Ugurugu/commit/3545718355c9b45699f546fd9f2e874dc3bfa11a)의 [작업 공간 회귀 시험](../../BUILDING.md#tool-order-panel-dragging-and-layer-controls) 27개를 실행해 모두 통과했다. 작업자 8개를 사용하고 설정·복구·로그 경로를 임시 폴더로 분리했다.

| 대상 | 확인한 동작 |
| --- | --- |
| [도구 막대](../../apps/ugurugu/src/ui/rail.rs)와 [배치 설정](../../apps/ugurugu/src/layout.rs) | 도구를 옮겨도 선택은 유지되고, 새 위치를 클릭하면 그 도구가 선택된다. 설정 저장과 다시 읽기, 중복·미등록 ID 처리도 확인했다. |
| [키보드](../../apps/ugurugu/src/ui/keyboard.rs) | Shift+F10 메뉴에서 위아래 이동과 초기화가 가능하고, 이전·다음 도구가 바꾼 순서를 따른다. |
| [패널](../../apps/ugurugu/src/ui/dock.rs) | 제목과 여백에서 묶음을 옮기고 탭 하나를 분리했다. 닫기 버튼과 레이어 행에서 시작한 드래그, 움직이지 않고 누른 상태에서는 패널이 분리되지 않았다. |
| [레이어 속성](../../apps/ugurugu/src/ui/layers.rs) | 폭 132pt에서 속성 여섯 개가 한 줄에 들어갔다. 각 속성의 실행 취소, 잠긴 레이어의 투명 픽셀 잠금 제한, 컬러·외곽선 세부 설정 표시를 검사했다. |

메모리에서 그린 화면의 입력 처리와 접근성 트리를 검사했다. 실제 창에서 아이콘의 가독성과 펜·터치 조작은 확인하지 않았다.

## 3.10.0 출시 확인

2026-12-15 [PR #299](https://github.com/nyabi-gh/Ugurugu/pull/299)의 커밋 `5f28e92b`에 [태그 v3.10.0](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.10.0)을 붙였다. [변경 사항](../../release-notes/3.10.0.en.md) · [출시 당시 사용 설명서](https://github.com/nyabi-gh/Ugurugu/blob/v3.10.0/docs/manual/ko/README.md)

| 단계 | 확인 결과 |
| --- | --- |
| 로컬 macOS | [창을 열지 않는 검사](../../BUILDING.md#local-checks-without-opening-a-native-window)에서 작업자 8개와 `UGU_REQUIRE_ADAPTER=1`로 디버그·릴리스 각각 1,274개 통과, 16개 제외. 새 Cargo 홈에서 `cargo deny --locked check advisories` 통과 |
| [PR 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49432990690)와 [main 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49433971118) | 각각 11개 작업 통과. Windows·macOS·Linux 테스트와 패키지 검사 포함 |
| [배포](https://github.com/nyabi-gh/Ugurugu/actions/runs/49434997885) | macOS Developer ID 서명과 공증, 세 플랫폼 패키지 실행 검사와 GitHub 게시 성공 |
| 게시 후 확인 | GitHub 최신 정식판에 Windows x64 설치 파일, macOS arm64 DMG, Linux x64 AppImage가 올라왔다. [자동 업데이트](https://github.com/nyabi-gh/Ugurugu/releases/tag/updates)의 세 플랫폼별 목록에서 3.10.0 항목과 해당 패키지 파일을 확인했다. |

실제 펜·터치 입력은 이번 출시 검사에 포함하지 않았다. [장치별 확인 범위](backlog.md#2-열린-gate)와 [대칭 블렌드 미리보기 측정](evidence.md#166-대칭-블렌드-미리보기-2026-12-15)은 따로 기록했다.

## 3.9.2 출시 확인

[PR #289](https://github.com/nyabi-gh/Ugurugu/pull/289)의 `578ceca2`에 태그 `v3.9.2`가 있다. 2026-12-13 [출시 작업](https://github.com/nyabi-gh/Ugurugu/actions/runs/49105284005)에서 소스 확인, 세 플랫폼 빌드, GitHub 게시가 모두 성공했다. [정식 릴리스](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.9.2)에서 Windows x64 설치 파일, macOS arm64 DMG, Linux x64 AppImage를 확인했다. [이 버전의 설명서](https://github.com/nyabi-gh/Ugurugu/blob/v3.9.2/docs/manual/ko/README.md)와 [변경 사항](../../release-notes/3.9.2.en.md)은 태그 시점 기준이다.

## 3.9.2 이후 개발판 검증

[PR #290](https://github.com/nyabi-gh/Ugurugu/pull/290)의 추가 기능을 [PR #292](https://github.com/nyabi-gh/Ugurugu/pull/292)에서 다시 점검했다. 편집·내보내기 시험은 [측정 근거 163절](evidence.md#163-선택-경계와-레이어-편집psd-저장-2026-12-14)에 있다. `293816ea`에서 `14dd0593`으로 바뀐 파일은 [다음 버전 변경 사항](../../release-notes/3.10.0.en.md)뿐이다.

2026-12-14 `14dd0593`의 [PR 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49228429390)와 [main 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49229486019)는 각각 11개 작업이 모두 성공했다. 세 운영체제의 패키지 검사와 Quality gate를 포함한다. PR 검사에서 macOS는 1,208개, Linux는 1,234개, Windows 디버그와 릴리스는 각각 1,197개 시험이 통과했다. 각 실행에서 15개씩 무시했다. macOS의 실제 대화 상자 시험은 CI에서 실행했다. 이 결과는 개발판 검사이며 배포 기록은 위의 태그별 항목에 둔다.

2026-12-14 `322fb8ed`의 [통과 그룹과 선택 변형 검사](evidence.md#164-통과-그룹-클리핑과-선택-변형-2026-12-14)는 macOS arm64에서 진행했다. [실제 창을 열지 않는 방법](../../BUILDING.md#local-checks-without-opening-a-native-window)으로 작업자 8개와 Metal 어댑터를 사용했다. 같은 범위에서 `1d5a8400`은 디버그와 릴리스 각각 1,209개 통과, 수정본은 각각 1,213개 통과였다. 두 버전 모두 실패 0개, 기본 제외 15개다. 네이티브 창을 여는 `dialog_owner`, Windows Sandbox, 실물 펜은 이 검사에 포함하지 않았다. 이전 PR의 CI 결과는 해당 커밋에만 적용된다.

### PR #293 병합 확인

2026-12-14 Windows x64에서 `c1512e2d`와 [PR #293](https://github.com/nyabi-gh/Ugurugu/pull/293) 수정본을 대상으로 [레이어 편집과 파일 교환 회귀 시험](evidence.md#165-레이어-편집과-파일-교환-2026-12-14)을 진행했다.

[Windows Sandbox GUI 시험](../../tools/sandbox/gui.ps1)의 `Layer buttons`는 수정 전 레이어 추가 후 `Duplicate layer`를 15초 동안 찾지 못해 실패했다. 같은 실행 파일로 `More layer commands`를 먼저 열도록 바꾼 뒤 추가·복제·아래와 병합·삭제를 통과했다. 수정된 앱의 릴리스 빌드로도 새 Sandbox에서 같은 단계를 통과했다. 각 단계에서 원래 레이어와 복제본 이름의 표시 여부를 검사했다.

작업자 8개와 `UGU_REQUIRE_ADAPTER=1`로 실행한 수정본의 전체 디버그·릴리스 시험은 각각 1,221개 통과, 15개 제외였다.

병합한 [`e054b7b9`](https://github.com/nyabi-gh/Ugurugu/commit/e054b7b9d1c7e7d2279a2bc49635047b60479cc1)의 [PR 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49248983959)와 [main 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49250320337)는 각각 11개 작업이 모두 성공했다. Windows·macOS·Linux의 시험과 패키지 검사, Quality gate를 포함한다.

## 3.9.1 출시 확인

2026-12-13에 [3.9.0 출시 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49065266907)가 철회된 `owned_ttf_parser 0.25.1`을 찾아 패키지 생성 전에 중단됐다. 로컬 검사는 통과했지만 GitHub에서 같은 결과가 나오지 않았다. 태그는 그대로 두었다.

[PR #285](https://github.com/nyabi-gh/Ugurugu/pull/285)에서 파서를 0.25.3으로 올리자 [Linux 빌드](https://github.com/nyabi-gh/Ugurugu/actions/runs/49065845536)에서 `ab_glyph 0.2.32`가 비공개 필드에 접근했다. 함께 쓰는 `ab_glyph`를 0.2.33으로 올린 뒤 [PR 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49066338304)와 [main 검사](https://github.com/nyabi-gh/Ugurugu/actions/runs/49067369450), 새 Cargo 홈에서의 보안 권고 검사가 통과했다.

`v3.9.1`은 `28c18e59`를 가리킨다. [출시 작업](https://github.com/nyabi-gh/Ugurugu/actions/runs/49068560694)이 끝난 뒤 [정식 릴리스](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.9.1)의 Windows x64 설치 파일, macOS arm64 디스크 이미지, Linux x64 AppImage를 확인했다. 각 플랫폼의 업데이트 목록에 있는 3.9.1 전체 패키지 이름도 `updates`에 게시된 파일과 대조했다. 설치된 앱에서 업데이트를 직접 적용하는 시험은 이 확인에 포함하지 않았다.

## 31. 패키지

macOS·Linux 패키지는 evidence.md 129절, Linux AppImage의 라이브러리는 evidence.md 156절에 있다.

**방법:** `cargo build -p ugurugu --release`, vpk 1.2.161.

| 항목 | 값 |
|---|---|
| exe (`+crt-static`) | 27,890,176 B, C 런타임 DLL 가져오기 없음(동적 CRT보다 +0.25MB) |
| Setup.exe / full nupkg | 23,075,112 B / 15,509,800 B |
| `vpk pack` | 2.3초 |
| 제3자 고지 | crate 262개, 라이선스 본문 77개, 약 439KB |
| 앱 의존 | 273개, 네이티브는 libwebp-sys·ring·rayon-core(`links`만) |

**결론:** 정적 CRT로 묶는다. 동적 CRT 빌드는 Sandbox(VC 런타임 없음)에서 창이 뜨지 않았다. 설치·실행·제거 smoke는 사용자 PC 레지스트리를 바꾸므로 CI(windows-2025, WARP)에서만 돈다.

## 36. 도구를 세션 밖으로 옮긴 뒤 pen-up

**질문:** 도구를 `Session`에서 창(`Canvas`)으로 옮기고 쓴 색을 창이 꺼내 기록하게 한 변경(문서 탭 1단계)이 pen-up을 느리게 하나.

**방법:** `crates/ugu-session/src/tests.rs`의 `pen_up_cost_on_a_large_document`(2048², 획 19,900개, 200점 획 100번, `end_stroke`만 잼), `--release`, `UGU_WORKER_THREADS=8`. 바꾸기 전(`dc6474ea` 워크트리)과 뒤를 번갈아 5번씩, 같은 PC.

| | p50 ms | p95 ms | max ms |
|---|---|---|---|
| 전 | 0.308~0.365 | 0.504~0.673 | 0.636~1.136 |
| 뒤 | 0.288~0.343 | 0.448~0.583 | 0.657~0.887 |

**결론:** 차이는 회차 사이 흔들림 안이다. 세션만 재는 시험이라 앱의 pen-up(evidence.md 18절)은 따로 재지 않았다. 앱에서 더해진 일은 쓴 색 한두 개를 꺼내 기록하는 것뿐이다(가설: 앱 pen-up에도 차이 없음).

## 39. 탭마다 복구 (Windows Sandbox)

**질문:** 탭 두 개에 그린 채 강제 종료하면 두 문서가 모두 돌아오나(`01ae1f54`).

**방법:** `tools/sandbox/gui.ps1`의 "Every tab comes back after a crash"(`prepare.ps1 -Scenario gui -Only`), release 빌드. 첫 탭에 획, Ctrl+N과 Enter로 둘째 탭에 획, 6초 뒤 복구 폴더를 보고 `Stop-Process -Force`, 다시 실행해 복구 질문 두 번에 Recover, 6초 뒤 폴더를 봄.

**결과:** 종료 전 `tab-0`·`tab-1` 둘 다 기록(보이지 않던 첫 탭 포함). 다시 실행하면 두 문서를 하나씩 묻고, 둘 다 새 창의 탭으로 열려 새 창 폴더 아래 다시 기록, 죽은 창 폴더는 남지 않음(1회, 통과). 화면에 `Untitled-recovered*` 탭 둘, 각각 획이 있다. 단위 시험은 `recovery::tests`(탭 문서를 하나씩 찾고 창 폴더는 마지막과 함께 감, 옛 형식 4개)와 `files::recovering`(보이지 않는 탭 기록, 닫은 탭 지움).

**남은 것:** 강제 종료 반복(`kill_probe.py`는 탭 폴더를 읽지만, Python이 없는 Sandbox에서는 돌지 않는다). 같은 이름의 복구 탭 둘은 구분이 어렵다(가설: 복구 대화상자의 크기·시각으로 구분).

## 40. 파일을 주고 실행하면 떠 있는 창으로

**질문:** 탐색기에서 파일 여러 개를 함께 열거나 창이 떠 있을 때 열면 한 창의 탭으로 가나. 넘기는 실행은 얼마나 걸리나.

**방법:** 호스트에서 release 빌드(`target/gui`), 설정·복구·로그 경로 격리, 화면·포커스는 보지 않고 프로세스와 로그만 봄. 시험 문서 4개(`crates/ugu-render/tests/regression`)로 `Start-Process`를 잇달아 4번(창 없음) → 6초 뒤 남은 프로세스 수. 이미 연 파일로 한 번 더 → 끝날 때까지 시간. 복구 경로만 다르게 한 번 더.

**결과(1회):**

| 경우 | 결과 |
|---|---|
| 창 없이 4개를 함께 | 창 1개, 나머지 3개는 코드 0으로 끝남. 그 창 로그에 넘겨받음 3번, 문서 열기 4번 |
| 창이 떠 있을 때 이미 연 파일 | 32 ms에 코드 0으로 끝남, 창 1개 그대로 |
| 복구 경로가 다른 실행 | 넘기지 않고 제 창을 엶(창 2개) |

단일 실행으로 바꾼 뒤(2026-10-13, 호스트, 1회): 파일 없이 3개를 함께 실행하면 창 1개(2개는 끝남), 창이 있을 때 파일 없이 실행하면 20 ms에 코드 0으로 끝나고 창 1개, 로그 파일은 창의 것 하나뿐(넘기고 끝나는 실행은 로그를 만들지 않음).

단위 시험: `ugu_win::instance::tests`(같은 키에만 감, 파일 없는 실행도 감, 받는 쪽이 없으면 `false`, 뮤텍스 차례), `files::tests::a_document_asked_for_twice_while_read_opens_one_tab`(읽는 동안 같은 파일을 두 번 받으면 탭 하나, 둘 다 답할 때까지 바쁨).

**남은 것:** 창이 앞으로 나오는지(`AllowSetForegroundWindow`·`SetForegroundWindow`)와 최소화된 창 복원은 화면을 봐야 하므로 Sandbox에서 본다. 관리자 권한 창에는 UIPI로 넘기지 못하고 새 창이 뜬다(가설, 시험 안 함).

## 42. 탭·넘기기·Tab 순회·화면 모음 (Windows Sandbox, 2026-10-13)

**방법:** 화면 모음과 탭 단계를 넣은 `tools/sandbox/gui.ps1`, `prepare.ps1 -Scenario gui -Only …`, release 빌드. 각 1회.

| 단계 | 결과 |
|---|---|
| A tab keeps its drawing while another is shown | 통과. 첫 탭 획의 어두운 픽셀 1,841, 새 탭으로 갔다가 Ctrl+Shift+Tab으로 돌아와 1,841 |
| A file opened from outside becomes a tab of the open window | 통과. 창을 최소화하고 파일을 주어 실행: 실행은 코드 0으로 끝남, 창 1개, 최소화가 풀리고 맨 앞(`GetForegroundWindow`), 탭 `handed`가 생김(빈 시작 탭 자리) |
| Every tab comes back after a crash | 통과(39절과 같음) |
| Tab moves the keyboard focus through the controls | 통과. 메인: File > Edit > View > Tools > Window > Help > 패널 > 설정 > Fit > 좌우 반전 > 회전 초기화 > 오른쪽 회전 > 각도 > 왼쪽 회전. 설정: 쪽 목록 4 > 테마 > 테마 색 > 언어 > 업데이트 > 기본값 > 닫기 > 처음으로 돌아감. 설정 쪽 목록의 포커스는 hover 채움뿐이라 선택 쪽과 구분되지 않아 테두리를 넣어 고침 |
| Screen set | 한국어·영어 61장, 놓침 1(ko 복구 안내: UI Automation `FromHandle` 시간 초과, en은 찍힘) |

처음 돌린 Screen set은 한국어 장면이 모두 빠졌다: 창이 준비됐는지를 영어 이름 `Canvas zoom percentage`로 찾았기 때문(스크립트 잘못, 언어별 이름으로 고침). Tab 단계의 첫 두 번은 시험 쪽 잘못이었다(앞 단계가 남긴 복구 질문, `Send-Keys`가 누르는 Alt가 포커스를 메뉴로 보냄).

상태 표시줄은 오른쪽부터 놓여 Tab 순서가 화면과 반대였다(Fit부터 왼쪽으로). `fab6e66`에서 화면 순서로 고쳤다(시험 `ui::keyboard::tab_crosses_the_status_bar_left_to_right`).

**남은 것:** Screen set 화면은 사용자가 본다(`%TEMP%\tabs-6-3\out`, 이 실행은 같은 이름에 번호를 붙이기 전 빌드). DPI 100%와 일본어 넘침은 아직 찍지 않았다.

## 45. 3.0.1 출시 전 Sandbox 확인 (2026-10-13)

**질문:** 3.0.0 뒤 고친 것(#35: 묻는 동안 탭 고정, 대기 변형 먼저 적용, 렌더·내보내기 panic, 프레임 수와 캐시, 키보드 UI 확대 끔)이 실제 창에서 깨뜨린 것이 없나. 설치·업데이트 흐름은 그대로인가.

**방법:** main `051a15e`의 release 빌드로 `tools/sandbox/prepare.ps1 -Scenario gui -Only <Screen set 둘을 뺀 15단계>`, 이어서 `-Scenario accept`(3.0.0 설치 → 3.0.1 피드).

**결과:** GUI 15단계 모두 통과. 탭 단계 5개(충돌 뒤 모든 탭 복구, 다른 탭을 보여도 그림 유지, Tab 순회, 밖에서 연 파일이 열린 창의 탭으로, 재생 중 누르기)는 첫 회에 통과. "Turn and flip the view"와 "Transform box cursors"는 첫 회에 UI Automation `FromHandle` 시간 초과로 실패했고 다시 돌려 통과. 인수 9단계 모두 통과(세 번째 회차). "Update that fails to download"는 두 회차 연속 같은 시간 초과였다. 그 단계 앱의 로그는 시작 한 줄뿐이었으므로 시작 중인 창에 UI Automation이 붙다가 끊긴 것으로 본다(가설, backlog B3-97). 시험 쪽 `Wait-Until`이 이 시간 초과를 "아직 없음"으로 보고 다시 묻게 고친 뒤 통과(체크섬 불일치 안내, 제목 `*`·3.0.0 유지).


## 46. 3.0.0에서 3.0.1로 실제 업데이트 (2026-10-13)

**질문:** 설치된 3.0.0이 GitHub `updates` 릴리스(`HttpSource`)에서 3.0.1을 찾아 받고 설치하나.

**방법:** `release-3.yml` 실행 38345478765로 3.0.1을 냄. `updates`의 자산과 `releases.win-x64.json`을 `gh release`로 확인. 3.0.0이 설치된 사용자 PC에서 앱이 띄운 업데이트를 받음.

**결과:** v3.0.1 릴리스에는 `Ugurugu-3.0.1-Windows-x64-Setup.exe`만 있다. `updates`에 `Ugurugu3-3.0.1-win-x64-full.nupkg`가 올라갔고 목록은 3.0.1 하나를 가리킨다(3.0.0 패키지는 자산으로 남음). 사용자 PC의 3.0.0이 업데이트를 띄웠고 3.0.1로 바뀌었다(사용자 확인).

## 47. id 할당기를 바꾼 뒤 pen-up (2026-10-13)

**질문:** 획·mask·레이어 id를 한 할당기(`ugu_core::store::FreeIds`, 최댓값 + 1, `u32::MAX`에 닿으면 빈 번호)로 모은 변경이 pen-up을 느리게 하나.

**방법:** 36절과 같은 `pen_up_cost_on_a_large_document`, `--release`, `UGU_WORKER_THREADS=8`, 3회.

**결과:** p50 0.261~0.277ms, p95 0.308~0.455ms, max 0.479~0.894ms. 36절의 "뒤"(p50 0.288~0.343, p95 0.448~0.583)와 같은 범위다.

**결론:** 늘 하던 대로 키를 한 번 훑어 최댓값만 구하고, 빈 번호가 필요할 때만 모아 정렬한다. 처음 판은 매번 id를 Vec에 모았는데 재기 전에 지금 모양으로 바꿨다.

## 49. 창 배치 (Windows Sandbox, 2026-10-13)

**질문:** 닫을 때의 자리·크기·최대화가 다음 시작에 그대로 돌아오나.

**방법:** `tools/sandbox/gui.ps1` "The window opens where it closed"(`prepare.ps1 -Scenario gui -Only …`), release 빌드. 300,200에 1100×700으로 옮겨 닫고 다시 열어 창 사각형을 읽음 → 최대화해 닫고 다시 열어 `IsZoomed` → 복원해 사각형.

**결과:** 첫 회 FAIL(기본 자리로 열림): 저장을 render 스레드에서 `window_handle()`로 하려 했는데 winit이 `tried to access window handle outside of the main thread`로 거절해 아무것도 저장되지 않았다. UI 스레드에서 받아 둔 hwnd를 render 스레드가 들도록 고친 뒤 통과: 300,200,1400,900으로 다시 열림, 최대화 유지, 복원하면 같은 사각형.

**함정:** 앞 회차 Sandbox를 강제 종료한 직후 띄운 회차는 로그온 명령이 돌지 않아 20분 동안 결과가 없었다(`Stop-Process`로 끄면 VM 프로세스 `vmmemWindowsSandbox`가 몇 분 넘게 남았다(2026-10-13 다시 봄). `wsb stop --id <wsb list의 id>`로 끈 뒤 띄운 회차는 바로 돌았다. Sandbox는 `wsb stop`으로 끈다.


## 53. 3.1.0 출시 전 확인 (2026-10-14)

**방법:** main의 release 빌드로 Windows Sandbox에서 `gui.ps1` 19단계(도형·둥근 픽셀 연필 단계 추가), `accept.ps1` 9단계(3.1.0 설치 → 3.1.1 피드)를 돌렸다. 첫 회는 `9863d6f`("Prepare the 3.1.0 release"), 다시 검토해 고친 뒤(`e32e1de`)는 같은 단계를 다시 돌렸다. 실패한 단계는 같은 빌드로 따로 다시 돌리고, 3.0.2 실행 파일(업데이트 피드의 `Ugurugu3-3.0.2-win-x64-full.nupkg`에서 꺼냄)을 같은 스크립트로 묶어 비교했다.

**결과:**

| 실행 | 빌드 | 결과 |
|---|---|---|
| GUI 전체 | `9863d6f` | 16/19. "재생 중 누르기"(펜 클릭 뒤 1초 동안 화면이 멈춤, 프레임 29 → 29), 화면 모음 두 단계(사진 3장이 `FromHandle` 시간 초과로 빠짐) |
| "재생 중 누르기"만 | `9863d6f` 3회, 3.0.2 2회 | 모두 통과 |
| 수용 | `e32e1de` | 8/9, 다시 돌려 한 번 더 같은 실패. "다운로드에 실패하는 업데이트"가 창이 뜬 지 약 1초 만에 `FromHandle` 시간 초과로 끝남(그 앱의 로그는 시작 줄 하나) |
| 수용 | 3.0.2 실행 파일 | 9/9 |
| 수용 | `e32e1de` | 9/9 |
| GUI 전체 | `e32e1de` | 19/19 |

시작 시간은 두 판이 같다(로그의 시작 → GPU 선택 3.4~3.9초, 두 판 수용 실행 7개씩). 실패한 단계는 모두 창이 막 뜬 때의 UI Automation 시간 초과로, backlog B3-97과 같은 모양이다. 3.1.0에서 더 자주 났는지는 회수가 적어 가리지 못했다(가설로 남김). "재생 중 누르기"의 한 번 실패도 다시 재현되지 않았다.

**출시:** 태그 `v3.1.0`(`e32e1de`) → `release-3.yml` 실행 38503894882 성공. `v3.1.0`에는 `Ugurugu-3.1.0-Windows-x64-Setup.exe`만, `updates`에 `Ugurugu3-3.1.0-win-x64-full.nupkg`가 더해지고 `releases.win-x64.json`이 3.1.0을 가리킨다. 다운로드 배지 workflow가 이어서 돌았다.

**남은 것:** 3.0.2에서 3.1.0으로의 실제 업데이트는 사용자 PC에서 보지 않았다.

## 54. 레이어 버튼 줄 (Windows Sandbox, 2026-10-14)

**방법:** `rust/layer-buttons` 브랜치(병합 뒤 지웠다. 이 절을 처음 적은 커밋은 `cccf6a7`)의 release 빌드로 `gui.ps1`의 "Layer buttons" 단계(100% UI, 영어)를 돌렸다. 레이어 추가 → 복제 → 아래와 병합 → 삭제를 UI Automation 이름으로 누르고, 레이어 이름(`Layer 2 copy`, `Layer 2`)이 생기고 없어지는지 본 뒤 버튼 줄을 찍었다. 같은 날 "Screen set at 100%"(세 언어 96장)도 돌렸다.

**결과:**

| 실행 | 결과 |
|---|---|
| Screen set at 100% (병합 아이콘 바꾸기 전) | 95/96장. `100-ko-export-webp` 한 장이 `FromHandle` 시간 초과로 빠짐(B3-97과 같은 모양). 휴지통이 줄 오른쪽 끝에 있음 |
| Layer buttons, 첫 회 | 실패: 편집 뒤 `Close-App`이 저장 안 한 변경 질문에 막힘. 기본 크기 창에서는 버튼 줄이 패널 아래로 가려 보이지 않음 → 단계를 100% UI로 띄우고 강제 종료·복구 폴더 정리로 끝내게 고침 |
| Layer buttons, 그 뒤 3회 | 모두 통과. 병합 아이콘을 32° 화살촉으로 그린 두 판은 16pt에서 화살촉이 바닥선과 뭉개져 Y자처럼 보였고, 이동 꺽쇠와 같은 폭의 머리로 바꾼 판에서 ⤓ 모양으로 읽힘 |

**결론:** 복제·병합·삭제가 이름으로 동작하고, 줄은 만들기 · 복제·병합 · 순서 · (오른쪽 끝) 삭제로 보인다. Sandbox는 기본 폭(300) 패널만 보았다. 좁은 패널에서 휴지통이 "아래로" 위에 겹치던 것은 재검토가 찾았고(패널 폭 약 270 이하), egui 시험이 폭 150~460에서 겹치지 않음을 확인한다.

## 59. 둥근 픽셀 연필의 점과 확대율 (이슈 #24, 2026-10-15)

**질문:** 이슈 #24에서 다른 앱의 둥근 픽셀 브러시는 칸이 보이는데 Ugurugu의 둥근 픽셀 연필은 매끈한 원으로 보인다.

**방법:** 사용자 비교 그림에서 다른 앱의 점들을 칸 격자로 되돌려 `ugu_render::pixel`의 둥근 칸 규칙(`Block::new`)과 비교했다. Windows Sandbox에서 `gui.ps1`의 "Round pixel dots at several zooms"로 픽셀 모드 둥근 픽셀 연필 40px 점 하나를 100%에서 찍고 100%·75%·300%로 바꿔 화면을 찍었다.

**결과:** 다른 앱의 점은 한 칸이 화면 약 3px이고, 7·8·20칸 점은 우리 규칙과 칸마다 같았다(11·14칸은 크기를 3px 단위로 어림한 탓으로 보이는 몇 칸 차이). 가장 큰 40칸 점의 줄 너비(8, 16, 20칸…)도 같다. Sandbox에서 Ugurugu의 점은 100%에서 화면 40×40px(회색 가장자리 0), 300%에서 120×120px에 위 줄이 3px씩 8·16·20칸으로 다른 앱 그림과 같고, 75%에서 29×29px에 회색 가장자리 60화소(100% 아래는 이웃 화소를 섞어 보인다)로 사용자 그림의 Ugurugu 쪽과 같은 모습이다.

**결론:** 칠하는 칸은 같고, 보이는 차이는 확대율이다. 사용자 그림의 Ugurugu 쪽은 100% 아래로 본 것으로 보인다(가설, 사용자에게 확인하지 않음).

## 60. 3.2.1 출시 (2026-10-15)

**방법:** `877d7bc`("Prepare the 3.2.1 release")의 release 빌드로 Windows Sandbox에서 `gui.ps1` 25단계, `accept.ps1` 9단계(3.2.1 설치 → 3.2.2 피드)를 돌렸다. 실패한 단계는 같은 빌드로 따로 다시 돌렸다.

**결과:**

| 실행 | 결과 |
|---|---|
| GUI 전체 | 23/25. "Layer buttons"와 "Screen set at 100%"(2장)가 UI Automation `FromHandle` 시간 초과로 실패(B3-97과 같은 모습). "A dragged shape keeps up with the pointer"는 31, 31, 32ms |
| 실패한 2단계 다시 | 2/2. 레이어 복제·병합·삭제, 100% 화면 99장 |
| 수용 | 9/9 |

"Round pixel dots at several zooms"는 통과했지만 첫 장(`round-dot-100`)의 확대율 칸이 500%였고 화면의 점도 약 200px(40칸 × 5)였다. 단계가 확대율을 `Set-Field`로 넣고 확인하지 않아서 생긴 일로, 75%와 300%는 맞게 찍혔다. 왜 100이 들어가지 않았는지는 보지 않았다(B3-130).

**출시:** 태그 `v3.2.1`(annotated, `877d7bc`) → `release-3.yml` 실행 38668342782 성공. `v3.2.1`에는 `Ugurugu-3.2.1-Windows-x64-Setup.exe`만, 본문 끝에 "What's Changed"(#71~#74)와 비교 링크가 붙었다. `updates`에 `Ugurugu3-3.2.1-win-x64-full.nupkg`가 더해지고 `releases.win-x64.json`이 3.2.1을 가리킨다. 다운로드 배지 workflow(38669448182)가 이어서 돌았다.

**남은 것:** 3.2.0에서 3.2.1로의 실제 업데이트는 사용자 PC에서 보지 않았다.

## 62. 채운 도형과 새 도형 (Windows Sandbox, 2026-10-15)

**방법:** 이 변경의 release 빌드로 Windows Sandbox에서 `gui.ps1`의 "Filled shapes"(초승달을 둘 다로, 사다리꼴을 채우기로 끌고 화면 화소를 읽음), "Shapes and the round pixel pencil", "A dragged shape keeps up with the pointer"를 돌렸다.

**결과:** 세 단계 모두 통과. 초승달의 두꺼운 쪽과 사다리꼴 가운데는 검고, 초승달의 파인 곳은 비었다. 끈 도형이 화면에 나오기까지 31, 31, 30ms(evidence.md 58절의 고친 빌드와 같은 범위). 첫 실행 화면에서 "Parallelogram"이 기본 폭(300) 패널의 세 칸 버튼을 넘쳐, `widgets::segmented`가 가장 긴 이름이 칸에 들어가지 않으면 칸 수를 줄이게 했다. 다시 돌린 화면에서 도형은 두 칸 다섯 줄로 들어간다.

## 67. 3.3.0 출시 (2026-10-15)

**방법:** `36ebab7`("Prepare the 3.3.0 release")의 release 빌드로 Windows Sandbox에서 `gui.ps1` 30단계, `accept.ps1` 10단계(3.3.0 설치 → 3.3.1 피드)를 돌렸다. 실패한 단계는 같은 빌드로 따로 다시 돌렸다.

**결과:**

| 실행 | 결과 |
|---|---|
| GUI 전체 | 30/30. "A dragged shape keeps up with the pointer"는 34, 28, 34ms. 새 단계 "Canvas size by dragging the frame"(1024 → 1271px, 늘어난 곳이 배경색, 적용 뒤 비율 일치)와 "A bucket fill during playback plays on"(채운 뒤에도 프레임이 넘어감) 통과 |
| 수용 | 9/10. "Update that fails to download"가 UI Automation `FromHandle` 시간 초과로 실패(B3-97과 같은 모습) |
| 실패한 1단계 다시 | 1/1. 내려받기 실패 안내(체크섬 불일치)가 나왔다 |

**출시:** 태그 `v3.3.0`(annotated, `36ebab7`) → `release-3.yml` 실행 38698999325 성공. `v3.3.0`에는 `Ugurugu-3.3.0-Windows-x64-Setup.exe`만, 본문 끝에 "What's Changed"(#75~#83)와 비교 링크가 붙었다. `updates`에 `Ugurugu3-3.3.0-win-x64-full.nupkg`가 더해지고 `releases.win-x64.json`이 3.3.0을 가리킨다. 다운로드 배지 workflow(38700313775)가 이어서 돌았다.

**남은 것:** 3.2.1에서 3.3.0으로의 실제 업데이트는 사용자 PC에서 보지 않았다.

## 69. 픽셀 그림의 내보내기 크기 (이슈 #24, 2026-10-15)

**질문:** 이슈 #24 사용자는 GIF로 내보내면 픽셀 칸이 보이지 않는다고 했다. 고치기 전에는 픽셀 모드 문서도 GIF 크기가 긴 변 512(`FIRST_EDGE`)에서 시작해 1024×768 문서가 면적 평균으로 줄었고, 이미지 내보내기에는 확대가 없었다(decisions.md 8절).

**방법:** 단위 시험 `an_image_enlarged_four_times_makes_each_pixel_a_four_by_four_block`(PNG 4배의 화소가 원본 화소의 4×4 블록과 같은지), `pixel_art_is_offered_its_last_enlargement_or_its_own_size`. Windows Sandbox에서 `gui.ps1`의 "Pixel art exports at its own size"가 설정 없이 새 문서에 픽셀 모드를 켜고 현재 프레임 이미지 내보내기와 움직이는 GIF 내보내기 창의 크기 칸을 UI Automation으로 읽었다.

**결과:** 두 시험 통과. Sandbox에서 두 창 모두 "Original size  (1024 × 768)"으로 시작했고, 이미지 창은 원본과 200·400%만 보였다(800%는 긴 변 4096을 넘음). 처음 두 번은 시험 스크립트가 실패했다(단계를 `Invoke-Word` 정의보다 앞에 둠, 애니메이션이 켜진 메뉴의 이름은 "Export current frame as image").

## 70. 3.3.1 출시 (2026-10-16)

**방법:** `7c9f67b`("Prepare the 3.3.1 release")의 release 빌드로 Windows Sandbox에서 `gui.ps1` 32단계, `accept.ps1` 10단계(3.3.1 설치 → 3.3.2 피드)를 돌렸다. 실패한 수용 실행은 같은 빌드로 전체를 다시 돌렸다.

**결과:**

| 실행 | 결과 |
|---|---|
| GUI 전체 | 32/32. "A dragged shape keeps up with the pointer"는 32, 32, 24ms. "Symmetry ruler"는 선 오른쪽 어두운 화소 0 → 210, "Pixel art exports at its own size"는 두 창 모두 원본 크기. "Round pixel dots at several zooms"의 첫 장은 이번에도 500%였다(B3-130) |
| 수용 | 9/10. "Run"(설치 뒤 첫 실행, 호스트 GPU)이 `CloseMainWindow` 뒤 30초 안에 끝나지 않았다. 앱 로그는 업데이트 확인 실패(오프라인)에서 멈췄고, 이어진 "Run on WARP"는 정상으로 닫혔다. 원인은 시험 스크립트가 winit의 이벤트 창을 주 창으로 잡은 것이었다(evidence.md 104절) |
| 수용 다시 | 10/10 |

**출시:** 태그 `v3.3.1`(annotated, `7c9f67b`) → `release-3.yml` 실행 38832910628 성공. `v3.3.1`에는 `Ugurugu-3.3.1-Windows-x64-Setup.exe`만, 본문 끝에 "What's Changed"(#84~#86)와 비교 링크가 붙었다. `updates`에 `Ugurugu3-3.3.1-win-x64-full.nupkg`가 더해지고 `releases.win-x64.json`이 3.3.1을 가리킨다. 다운로드 배지 workflow(38834183528)가 이어서 돌았다.

**남은 것:** 3.3.0에서 3.3.1로의 실제 업데이트는 사용자 PC에서 보지 않았다.

## 71. 대칭자를 켠 페인트통 (2026-10-16)

**방법:** `7ed7af2`의 release 빌드로 Windows Sandbox에서 `gui.ps1`의 "The bucket fills where the symmetry ruler mirrors"를 돌렸다. 대칭자 도구로 가운데에 세로선을 놓고, 브러시로 왼쪽에 닫힌 상자를 그려(오른쪽에 대칭으로 그려짐) 왼쪽 상자 안만 페인트통으로 눌렀다. 두 상자 가운데와 상자 아래(종이 높이의 88%)의 정사각형(한 변이 종이 높이의 1/6) 안 어두운 화소를 셌다.

**결과:** 누른 상자 0 → 1764, 대칭 상자 0 → 1764, 상자 아래 0. 스크린샷에서도 두 상자가 모두 채워졌다.

## 74. 간체 중국어 화면 (2026-10-16)

**방법:** 간체 중국어를 더한 release 빌드로 Windows Sandbox에서 `gui.ps1`의 "Screen set at 100%"(ko·en·ja·zh-Hans, 인터페이스 100%)를 돌렸다. 언어마다 메뉴·도구 설정·설정 창·대화상자·도움말 등 33장을 찍는다.

**결과:** 중국어 33장을 모두 찍었고, 로그의 인터페이스 언어는 `zh-Hans`였으며 "cannot read the Chinese interface font"는 없었다. 메뉴, 설정 창, 도움말을 눈으로 보았고 네모로 깨진 글자나 넘친 글은 보지 못했다. 이 단계는 한국어 3장(글자·스포이드 도구 등)이 UI Automation `FromHandle` 시간 초과(B3-97)로 빠져 실패로 끝났다. Sandbox는 한국어 Windows라, 다른 언어판 Windows에 `msyh.ttc`가 있는지는 이 실행으로 알 수 없다. 글꼴을 읽는 시작 비용은 evidence.md 86절.

## 75. CI의 Rust Windows 작업 시간 (2026-10-16)

CI를 나눈 뒤의 값은 evidence.md 76절에 있다. 당시 작업 규칙을 적던 `CLAUDE.md`는 이제 `@AGENTS.md`로 같은 규칙을 읽는다.

**질문:** CLAUDE.md가 "약 20분"이라고 적은 `ci.yml`의 Rust Windows 작업은 실제로 얼마나 걸리나.

**방법:** `gh api repos/nyabi-gh/Ugurugu/actions/workflows/ci.yml/runs`로 실행 437개(2026-07-30~2026-10-16)를 모으고, 실행마다 `actions/runs/<id>/jobs`의 "Rust Windows" 작업 `started_at`~`completed_at`을 쟀다. 지금의 작업 정의(단계 18개: 시험, release 빌드, 패키지, 설치 smoke까지)로 **성공한** 실행만 센다. 건너뛴 작업(문서만 바뀐 실행), 실패, 취소는 뺀다. 같은 실행의 재시도는 한 번만 셌다.

**결과:** 2026-10-11부터 2026-10-16까지 119회.

| 값 | 초 | 분 |
|---|---|---|
| 중앙값 | 500 | 8.3 |
| p25 / p75 | 462 / 541 | 7.7 / 9.0 |
| p90 | 616 | 10.3 |
| 최대 | 1,269 | 21.1 |

pull_request 71회는 중앙값 486·p90 609초, push 48회는 511.5·619초다. 600초를 넘은 것이 14회, 900초를 넘은 것이 7회다. 단계의 중앙값은 Test 123초, rust-cache 복원 96초, Release build 91초, Package 49초, Dependencies(`cargo deny`) 47초, Install Velopack 16초, Clippy 13초다.

가장 오래 걸린 1,269초(실행 38663756503)는 로그에 "No cache found."가 있어 캐시 없이 모두 새로 빌드한 때다(Clippy 164, Test 366, Release build 542초). 900초를 넘은 7회 중 로그를 더 본 1,259초(실행 38142816529)와 1,092초(실행 38589963713)는 정확한 키가 없어 앞의 키(restore-key)로 캐시를 복원했고, 캐시를 다시 저장하는 단계가 190초와 504초였다. 나머지 4회의 로그는 보지 않았다. 캐시가 정확히 맞은 최신 push(실행 38860401617, 410초)는 같은 키 "Cache hit"로 1,325MB를 복원했다.

이 값은 이 저장소의 GitHub 호스트 러너(windows-2025) 기록이고, 캐시 상태가 실행마다 다르다. "약 21분"은 캐시가 없던 1회의 값이라 표본 하나다.

## 77. Sandbox의 UI Automation 시간 초과 (2026-10-16)

**질문:** 시험 스크립트의 `Wait-Until`은 UI Automation 시간 초과를 다시 묻는데, 왜 `FromHandle` 시간 초과 단계가 1초 안에 실패했나(B3-97).

**방법:** 이 PC에 남은 Sandbox 결과(`results.md`, 2026-10-13~16)에서 시간 초과로 실패한 단계를 모았다. Sandbox가 시험을 돌리는 Windows PowerShell 5.1에서 `Marshal.GetExceptionForHR(0x80131505)`의 형식을 보았다. `common.ps1`을 불러 가짜 조건(UI Automation처럼 `ThrowExceptionForHR(0x80131505)`를 두 번 던진 뒤 값을 냄)을 고치기 전과 뒤로 돌렸다.

**결과:** 결과 파일 14개에서 17단계가 모두 `Exception calling "FromHandle" ... "Operation timed out. (Exception from HRESULT: 0x80131505)"`로 실패했다. 그중 "Update that fails to download" 7회는 `Press` → `Find-Element`, 곧 `Wait-Until` 안에서 불렸다. .NET Framework는 0x80131505(COR_E_TIMEOUT)를 `System.Runtime.InteropServices.COMException`으로 바꾸고 메시지도 같은 꼴이다. `Wait-Until`은 가장 안쪽 예외가 `TimeoutException`일 때만 다시 물었으므로 곧바로 다시 던졌다. 가짜 조건은 고치기 전 곧바로 FAIL, 고친 뒤 "pass after retry"(무엇을 두 번 다시 물었는지 남김)였다. 잘못된 창 핸들의 `ElementNotAvailableException`(0x80040201)은 고친 뒤에도 곧바로 실패하고 결과에 형식과 HRESULT가 남는다.

**결론:** `Wait-Until`은 시간 초과를 형식이 아니라 HRESULT로 알아보고, 밖에 있던 `FromHandle` 호출(`Test-Named`, 저장 대화상자 이름, 양파 껍질 단추, `pointer.ps1`의 `Get-Value`·`Set-Toggle`)도 그 안에서 부른다. 다시 물어 통과한 단계는 "pass after retry"로 남아, 창이 시작 직후 답하지 않는 앱 쪽 원인(B3-97)을 가리지 않는다.

**Sandbox:** 고친 스크립트로 `gui.ps1 -Only`의 "Save dialog with another extension typed"와 "Key opacity, pivot and onion settings"를 돌려 둘 다 pass(다시 물음 없음)였다. 이번 실행에서는 시간 초과가 나지 않아 실제 "pass after retry"는 아직 보지 못했다.

## 79. 256보다 큰 픽셀 그림의 확대 GIF (이슈 #24, 2026-10-17)

**질문:** 이슈 #24 사용자는 캔버스가 256×256 이하일 때만 확대 GIF에 픽셀 블록이 보이고, 512×512 이상은 200·400·800%를 골라도 보이지 않는다고 했다. 앱이 큰 캔버스에서 블록이 아닌 GIF를 쓰는가.

**방법:** Windows Sandbox에서 `gui.ps1`의 "Enlarged pixel art GIFs of larger canvases"를 돌렸다. 설정의 `pixelExportScale`을 2와 4로 두고 앱을 켜, 512×512와 1000×1000 픽셀 모드 새 문서에 픽셀 연필로 한 획(30프레임 문서)을 긋고 움직이는 GIF로 내보냈다. 단계는 GIF 창의 크기 칸을 읽고, 파일 첫 프레임이 그 크기인지, 왼쪽 위부터 배율×배율 칸마다 한 색인지 센다. 호스트에서도 Pillow로 같은 파일을 따로 셌다. 3.3.2 코드(main 8627930)의 release 빌드, 기본 메모리 Sandbox와 `prepare.ps1 -MemoryInMB 16384` Sandbox에서 한 번씩.

**결과:**

| 캔버스 · 고른 배율 | GIF 크기 | 한 색이 아닌 칸 | 내보내기 시간(16GB Sandbox, ms) |
|---|---|---|---|
| 512 · 200% | 1024×1024 | 0 | 254 |
| 1000 · 200% | 2000×2000 | 0 | 624 |
| 512 · 400% | 2048×2048 | 0 | 679 |
| 1000 · 400% | 4000×4000 | 0 | 2,778 |

GIF는 모두 두 색(흰 바탕과 획)이었다. 기본 메모리 Sandbox에서는 1000·400%가 그 PC의 내보내기 예산을 넘어 창이 200%(2000×2000)로 열렸고(`files.rs` `export_animation`이 예산에 드는 다음 크기를 고름), 그 파일도 2×2 칸이 모두 한 색이었다. 나머지 셋은 16GB와 같았다.

**결론:** 512와 1000 캔버스에서도 앱은 고른 배율대로 한 픽셀을 블록으로 쓴다. 사용자가 블록을 보지 못한 것은 1024 이상인 GIF를 이미지 보기 프로그램이 창에 맞게 줄여 보였기 때문이라는 것이 **가설**이다(사용자가 쓴 프로그램은 확인하지 않음). 1000·2000 캔버스에는 800%가 없다(긴 변 4096 상한, `export.rs` `MOST_ENLARGED`).

**시험 스크립트:** 저장 대화상자에 친 이름은 앞 글자가 빠지기도 해서(경로를 치면 "경로가 없습니다", 이름만 치면 다른 이름으로 저장), 단계는 문서 폴더에 새로 생긴 GIF를 가져온다. 새 Sandbox의 첫 파일 대화상자는 20초 안에 뜨지 않은 적이 있어 90초 기다린다. 크기 목록은 UI Automation으로 펼쳐지지 않은 적이 있어 설정으로 배율을 정한다.

## 83. 픽셀 크기가 있는 새 픽셀 그림 (이슈 #24, 2026-10-17)

**질문:** 이슈 #24 사용자는 512·1000·2000 캔버스에서도 100%와 GIF에서 픽셀이 블록으로 보이기를 바랐다(79절: 파일은 블록이지만 블록 크기는 배율이라, 큰 캔버스를 크게 확대한 GIF는 뷰어가 줄여 보였다). 완성 그림 크기와 픽셀 크기를 고르면 그 그림이 되는가.

**방법:** 단위 시험 `a_picture_of_bigger_pixels_is_a_smaller_canvas_enlarged_on_export`(캔버스 크기와, 고를 수 있는 픽셀 크기마다 내보내기 창이 완성 그림 크기로 시작하는지), `pixel_art_of_bigger_pixels_is_a_smaller_canvas_exported_enlarged`(새 문서), `fitting_enlarges_pixel_art_of_any_size_by_whole_times`(고치기 전 300×200 픽셀 그림이 1배로 맞춰져 실패). Windows Sandbox에서 `gui.ps1`의 "Pixel size of a new pixel art document": 새 문서 창에 1000×1000, 픽셀 모드, 4×를 고르고 만든 뒤 확대율, 화면의 캔버스 너비, GIF 창의 크기 칸을 읽었다.

**결과:** 시험 모두 통과. Sandbox(창 1600×1000, 화면 배율 150%)에서 캔버스는 250×250, 확대율 200%(그 창에 들어가는 정수 배율), 화면 너비 499px, GIF 창은 "1000 × 1000 (400%)"로 시작했다. 처음 화면에서는 픽셀 크기 설명이 왼쪽 좁은 칸에서 여섯 줄로 접혀, 설명을 선택 아래 카드 너비로 옮긴 뒤 다시 돌려 두 줄이 되었다.

**사용자 확인:** 2026-10-17 사용자가 main(`d1af69a4`)의 release 빌드로 픽셀 크기가 있는 새 픽셀 그림을 그리고 내보내 보고 통과로 판정했다. 픽셀 모드를 직접 써 보는 일(3.0.1부터 열려 있던 사용자 확인)도 이것으로 닫았다.

## 84. 3.4.0 출시 (2026-10-17)

**방법:** `b199008`("Prepare the 3.4.0 release")의 release 빌드로 Windows Sandbox에서 `gui.ps1` 35단계, `accept.ps1` 11단계(3.4.0 설치 → 3.4.1 피드)를 돌렸다.

**결과:**

| 실행 | 결과 |
|---|---|
| GUI 전체 1 | 33/35. "Enlarged pixel art GIFs of larger canvases"는 GIF 창이 원본 크기로 열려 실패했다: 단계가 설정 `pixelExportScale`로 배율을 정했는데, #105부터 픽셀 그림을 새로 만들면 그 문서의 픽셀 크기(기본 1)가 배율이 된다(decisions.md 4절). 단계를 새 방식(완성 그림 = 캔버스 × 배율, 픽셀 크기 선택)으로 고쳤다. "Canvas size by dragging the frame"은 적용 뒤 비율 1.712(기대 1.664)로 실패했다. 화면의 종이가 캔버스 영역 왼쪽 밖까지 있었다 |
| 두 단계만 다시 | 둘 다 통과(캔버스 크기 비율 1.658, 기대 1.655) |
| GUI 전체 2 | 33/35. 캔버스 크기는 통과(1.673, 기대 1.665). "Save dialog with another extension typed"는 저장 대화상자를 20초 안에 찾지 못했고, GIF 단계는 첫 새 문서 창의 너비 칸을 15초 안에 찾지 못했다(그 단계의 화면은 남지 않음). 두 번 다 앱 로그에는 오류가 없다 |
| 세 단계만 다시 | 저장 대화상자 대기를 90초로 늘리고 GIF 단계에 새 문서 창 화면을 남기게 한 뒤 셋 다 통과 |
| 수용 | 11/11 |

각 단계는 적어도 한 번 통과했다. 캔버스 크기 단계가 첫 실행에서만 실패한 원인은 89절에 있다(앞 단계가 남긴 이동 도구의 손잡이). 새 Sandbox의 첫 파일 대화상자가 20초를 넘는다는 것은 재지 않은 가설이다.

**출시:** 태그 `v3.4.0`(annotated, `b199008`) → `release-3.yml` 실행 39028724491 성공. `v3.4.0`에는 `Ugurugu-3.4.0-Windows-x64-Setup.exe`만, 본문 끝에 "What's Changed"와 비교 링크가 붙었고 Latest다. `updates`의 `releases.win-x64.json`이 3.4.0을 가리킨다.

## 88. 헤드리스로 그린 UI 화면 (2026-10-21)

**질문:** Windows Sandbox가 없는 PC에서(2026-10-20에 새로 설치, `WindowsSandbox.exe`·`wsb` 없음) 데스크톱에 창을 띄우지 않고 UI를 볼 수 있나. 기본 배치가 흔한 화면 크기에서 어떻게 보이나.

**방법:** 저장소 밖 복제본에 `ui/keyboard.rs`의 `Window`처럼 `ui::window`를 돌리는 무시된 시험을 넣고, egui가 낸 도형을 `tessellate`해 CPU에서 삼각형으로 칠했다(premultiplied, 감마 공간에서 섞음: 표시 swap chain이 sRGB가 아니다). 캔버스는 `canvas.display()`를 `shown_placement()`로 옮겨 그렸다. 장면은 egui 키 이벤트, AccessKit 클릭, `Canvas::apply`의 획으로 만들었고, 파일 대화상자는 막고 설정·복구·로그 경로는 격리했다. debug 빌드로 한 장에 약 2.5초. 툴팁은 나오지 않았고 OS 대화상자·커서는 그리지 않는다. 한국어·영어·일본어·간체 중국어, 100%(1600×900)·150%(물리 1920×1000)·4K 150%(물리 3840×2060), 어둡게·밝게로 65장(`70c10b0`). 하네스는 저장소에 두지 않았다.

**결과:**

| 무엇 | 본 것 |
|---|---|
| 첫 실행 창 | 저장된 배치가 없으면 주 모니터의 90%×80%(`app.rs` `first_size`)라 1920×1080·150%에서 논리 1152×576이다. 왼쪽 도크는 색상 패널 머리까지, 오른쪽은 레이어 머리까지만 보이고 색상 휠·색상 기록·레이어 버튼은 도크를 스크롤해야 보인다 |
| 1600×900(100%) | 색상 기록과 현재 색 칸이 잘리고 레이어 목록은 2~3줄이다. 우글거림 패널은 클래식 스타일에서 쓰지 않는 비활성 행 6개를 보인다 |
| 4K 150%(논리 2560×1373) | 모든 패널이 보이고 레이어 목록이 넉넉하다 |
| 도구를 바꿀 때 | 도구 설정 높이가 도구마다 달라 그 아래 색상 휠이 수백 px 오르내리고, 도형 도구에서는 화면 밖으로 나간다 |
| 선택 카드 설명 | `shape_option`이 설명을 한 줄로 그려 기본 폭에서 "픽셀 단위"가 네 언어 모두, "부드럽게"가 영어·일본어에서 잘렸다 |
| 아이콘 | 캔버스 회전이 실행 취소·다시 실행, 보기 좌우 반전이 선택 좌우 반전, 선 속성 편집이 브러시 도구와 같은 아이콘이었다 |
| 레이어 이름 | 한국어 화면에서 "Layer 2", "Group 1", "Animation 1", 사본은 "Layer 2 사본" |

**고친 뒤(PR #117):** 같은 방법으로 카드 설명이 줄바꿈되고(영어는 3줄), 레이어 줄이 "레이어 2·그룹 1·애니메이션 1"과 "100% 일반"이며, 새 아이콘 넷이 16·18pt에서 다른 아이콘과 구분되고, 기본값 복원이 설정 위에 확인 창을 띄우는 것을 봤다. 시험은 `ui::tests::an_options_text_wraps_inside_its_card`, `ui::actions::tests::no_two_actions_show_the_same_glyph`, `ui::keyboard::restoring_the_default_settings_asks_first`, ugu-session의 `whatever_adds_a_layer_names_it_with_the_windows_namer`, `i18n::tests::every_language_numbers_what_is_added`이고, 앞의 넷은 고치기 전 코드(또는 그 줄을 되돌린 코드)에서 실패했다.

**남은 것:** 배치·기능 공백은 backlog.md에 출처 "2026-10-21 UI 검토"로 있고, 도크 높이는 evidence.md 91절에서 쟀다. 2026-10-21 Sandbox를 켠 뒤 GUI 실행의 "Screen set"(89절)이 같은 화면을 실제 창으로 찍었다.

## 89. 3.4.2 출시 (2026-10-21)

**고친 것:** 3.4.1 뒤의 #114·#115, UI 검토의 빠른 고침 #117, 업데이트 TLS의 RustSec 권고 둘(#118). #118은 `cargo update -p webpki-roots -p rustls-webpki`로 Cargo.lock의 두 crate만 바꿨고(`webpki-roots` 1.0.9 → 1.0.10, `rustls-webpki` 0.103.15 → 0.103.16), `cargo deny --locked check`가 다시 통과했다.

**방법:** `4c98944`("Prepare the 3.4.2 release")의 release 빌드로, 이 PC에서 처음 켠 Windows Sandbox(앱 0.8.107.0)에서 `gui.ps1` 35단계와 `accept.ps1` 11단계(3.4.2 설치 → 3.4.3 피드)를 돌렸다. 이 PC의 `wsb`는 PATH에 없고 Sandbox 앱 폴더(`C:\Program Files\WindowsApps\MicrosoftWindows.WindowsSandbox_…`)에 있다. `prepare.ps1 -ShutDown`으로 스크립트가 끝나면 Sandbox가 꺼지게 했고, 세 실행 모두 스스로 꺼져 `wsb list`가 비었다.

**결과:**

| 실행 | 결과 |
|---|---|
| GUI 전체(약 35분) | 34/35. "Canvas size by dragging the frame"이 적용 뒤 비율 1.712(기대 1.664)로 실패. "A dragged shape keeps up with the pointer"는 31, 16, 32ms |
| 캔버스 크기 단계만 다시(고친 단계) | 통과(1.658, 기대 1.655) |
| 수용 | 11/11 |

**캔버스 크기 단계:** 3.4.0 첫 실행도 같은 1.712로 실패했다(84절). 앞의 애니메이션 단계들이 설정 파일에 이동 도구를 남겨, 캔버스 크기를 적용한 뒤 레이어 자세 상자의 손잡이가 종이의 위·아래 변 가운데에 그려졌다. `Find-Paper`는 창 가운데의 가로줄과 세로줄을 따라 종이 색이 끝나는 곳을 찾으므로, 세로줄이 손잡이를 지나면 높이가 짧게 잡힌다. 남은 화면(`47-canvas-size-applied.png`)에서 같은 방법으로 재면 손잡이가 있는 x 850~861은 높이 384~386px, 그 밖은 396px이고, 폭 약 657px이면 1.71이다. 앱은 52%에서 1278×768을 맞게 그렸다. 단계가 시작할 때 설정 파일을 지우게 고쳤다(알려진 상태가 필요한 다른 단계처럼).

**CI:** "Rust Windows release tests"가 PR #119와 main(둘 다 `4c98944`)에서 `ugu-render` 시험 프로세스의 0xC0000005로 실패해 그 job만 다시 돌렸고, 둘 다 통과했다. 원인과 고침은 evidence.md 90절.

**출시:** 태그 `v3.4.2`(annotated, `4c98944`) → `release-3.yml` 실행 39606851537 성공. `v3.4.2`에는 `Ugurugu-3.4.2-Windows-x64-Setup.exe`만, 본문 끝에 "What's Changed"(#113~#119)와 비교 링크가 붙었고 Latest다. `updates`의 `releases.win-x64.json`이 3.4.2를 가리키고, 다운로드 배지 실행도 성공했다.

## 93. 작은 창 배치의 Sandbox 확인 (2026-10-22)

**질문:** #121·#122의 작은 창 배치가 실제 창과 실제 마우스에서도 헤드리스 시험(evidence.md 91절)대로 움직이나. 창을 복원한 뒤 크기를 정하게 바뀐 `gui.ps1`에서 기존 단계가 그대로 통과하나.

**방법:** Windows Sandbox(화면 3050×1668, 150%, 논리 2033×1112)에서 `gui.ps1` 새 단계 "Splits and the menu bar of a small window"와 기존 단계 셋을 main `dedaf8a`의 release 빌드로 돌렸다. 새 단계는 새 설정으로 첫 창을 열고, 1600×1000 물리 창에서 메뉴 줄 오른쪽 버튼의 위치를 읽고, 왼쪽 도크의 첫 경계("Height of the Tool settings panel", AccessKit slider)를 `mouse_event`로 4px씩 60px 끌고, UI Automation으로 포커스를 준 뒤 ↓, 레이어 혼합 모드 목록을 연 채 ↓ 두 번을 보낸다.

**결과:**

| 볼 것 | 결과 |
|---|---|
| 첫 실행 | 최대화. 2033×1112의 80%인 890pt가 1000pt보다 작으니 `app.rs` `first_place`대로다 |
| 메뉴 줄 오른쪽 | 패널 1468, 실행 취소 1537, 다시 실행 1588(창 가운데 850) |
| 경계 위 커서 | `sizens` |
| 60px(40pt) 끌기 | 고치기 전 178 → 213(35pt), 고친 뒤 178 → 218(40pt) |
| 포커스 뒤 ↓ | +16pt(`SPLIT_STEP`) |
| 목록이 열린 동안 ↓ 두 번 | 목록이 열린 채이고 경계 높이가 그대로다. 목록 안 강조가 옮겨 갔는지는 스크린샷으로 보이지 않아 확인하지 못했다 |
| 기존 단계 | "Docks of a short window", "Canvas size by dragging the frame", "The window opens where it closed" 통과 |

경계는 egui가 끌기로 보기 전에 움직인 거리(누른 곳에서 약 6pt)를 `drag_delta`에 넣지 않아 포인터보다 그만큼 뒤처졌다. `ui/dock.rs` `split`이 끌기가 시작된 프레임에 누른 곳부터의 거리를 쓰게 고쳤다. 시험 `dock::tests::the_split_between_two_groups_moves_with_a_drag_and_the_arrow_keys`는 2pt씩 끌고 60pt를 기대하며, 고치기 전에는 54pt로 실패한다.

## 95. 3.4.3 출시 (2026-10-22)

**고친 것:** 3.4.2 뒤의 #121·#122(작은 창 배치), #124(펜을 뗄 때 찍은 앨리어싱 선, evidence.md 92절), #125(캔버스 배경), #126(선택·레이어·애니메이션 메뉴와 새 키), 3.4.1~3.4.3 검토 두 차례의 고침 #127·#128, #129(끄는 동안의 채운 도형, evidence.md 94절), #130(시험만).

**방법:** `b096d66`("Prepare the 3.4.3 release")의 release 빌드로 Windows Sandbox에서 `gui.ps1` 36단계, `pointer.ps1` 13단계, `accept.ps1` 11단계(3.4.3 설치 → 3.4.4 피드)를 하나씩 돌렸다. `-ShutDown` 없이 띄우고 마지막 단계의 줄이 results.md에 생기면 `wsb stop --id`로 닫았다. 같은 날 앞선 `-ShutDown` 실행들 뒤에는 사용자 화면에 Sandbox 오류가 떴고(문구는 받지 못함) `WindowsSandboxServer` 프로세스가 남았는데, 이 방식으로는 오류가 없었고 프로세스도 남지 않았다(사용자 확인).

**결과:**

| 실행 | 결과 |
|---|---|
| GUI 전체(43분) | 36/36. Tab 포커스가 새 메뉴 순서(파일 > 편집 > 선택 > 레이어 > 보기 > 애니메이션 > 도구 …)를 지남 |
| pointer 첫 실행(1.3분) | 12/13. "Pen pressure off draws at full pressure"가 메인 창에서 "Use tablet pressure"를 찾다 실패 |
| pointer 고친 뒤 | 다섯 번 중 두 번은 첫 단계 전에 끝나 results.md가 없었고, 한 번은 설정 창이 열린 채 남아 뒤 단계들이 실패했고, 마지막 번 13/13 |
| 수용 | 11/11 |

**pointer 스크립트:** 필압 스위치는 2026-10-12(`965e400`)부터 설정 > 그리기 탭에 있어 그 단계는 3.0.0 이후 늘 실패했을 것이다(그동안 출시 전 실행에 pointer가 없었다). 설정을 Ctrl+,로 열고 그리기 탭(접근성 패턴은 Toggle)에서 바꾼 뒤, 실패해도 Esc로 닫게 했다. 결과 없이 끝난 실행은 `Start-Probe`가 단계 밖에서 앱의 UI Automation 응답을 10초만 기다리다 시간 초과로 스크립트를 끝낸 것이다(앱 로그는 시작 뒤 정상). 막 로그온한 Sandbox의 첫 시작은 더 걸린다: 같은 날 GUI 실행에서도 첫 시작이 15초 안에 답하지 않은 적이 있다. 첫 시작은 60초까지 기다리고, 실패하면 "Start the app" 줄을 남기고 끝나게 했다.

**CI:** PR #131과 main(둘 다 `b096d66`, Cargo.lock이 바뀌어 캐시 없음) 통과.

**출시:** 태그 `v3.4.3`(annotated, `b096d66`) → `release-3.yml` 실행 39766632731 성공(약 13분). `v3.4.3`에는 `Ugurugu-3.4.3-Windows-x64-Setup.exe`만, 본문 끝에 "What's Changed"(#120~#131)와 비교 링크가 붙었고 Latest다. `updates`에 `Ugurugu3-3.4.3-win-x64-full.nupkg`가 더해지고 `releases.win-x64.json`이 3.4.3을 가리킨다. 다운로드 배지 실행(39768202064)도 성공했다.

## 97. macOS에서의 빌드 상태와 ARM의 SIMD 수준 (2026-10-28)

앱의 fixture로 다시 잰 값은 evidence.md 101절, FMA를 뺀 NEON 구현은 evidence.md 115절에 있다.

**질문:** 지금 트리 중 무엇이 macOS(Apple Silicon)에서 빌드·시험되나. Vello CPU를 ARM에서 NEON으로 그리면 x86 SSE4.2와 바이트가 같나.

**방법:** Apple Silicon Mac(macOS, arm64). 환경 절의 Windows PC가 아니다, main `843b5a4`, 툴체인 1.99.0 `aarch64-apple-darwin`. 빌드는 패키지마다 `cargo check --locked -p <패키지> --all-targets`, 시험은 `cargo test --locked -p ugu-core -p ugu-io -p ugu-session -p ugu-text`(debug). SIMD는 저장소 밖 시험 프로그램(`vello_cpu` =0.3.0 `u8_pipeline`·`multithreading`, `fearless_simd` =0.7.0에 `force_support_fallback`)이 같은 장면을 수준마다 그려 RGBA8 결과를 바이트로 비교했다. 장면: 1024², Normal·Multiply·Screen·Overlay 레이어 4개(불투명도 0.8), 레이어마다 xorshift로 만든 2차 곡선 40조각 경로 1,500개(⅓ 채우기, ⅔ 굵기 1~13 선), 반투명 색(alpha 0.2~0.8), 7번째마다 두 점 방사형, 11번째마다 선형 그라디언트, 작은 회전 변환, 레이어마다 사각형 하나. x86은 같은 프로그램을 `x86_64-apple-darwin`으로 빌드해 Rosetta 2로 돌렸다. 시간은 그리기 호출부터 `render`까지 벽시계(인코드·래스터·합성), 3 round.

**결과(빌드):** `ugu-core`·`ugu-io`·`ugu-session`·`ugu-text`는 빌드된다. `ugu-render`·`ugu-win`·`ugurugu`·`ugu-doc`·`render-bench`는 `windows` crate(`windows-future`)가 컴파일되지 않아 실패한다. 시험은 core 123·io 68·session 102개 통과, `ugu-text` 4개 중 2개 실패(`letters_become_closed_contours_below_and_right_of_the_origin`의 크기, `each_line_starts_lower_and_empty_lines_count`의 줄 높이). `Fonts::new`의 대체 글꼴이 Windows 글꼴 이름(Malgun Gothic, Segoe UI, Yu Gothic UI, Microsoft YaHei)뿐이라 macOS에서는 `sans-serif`가 다른 글꼴로 풀린 것이 원인이다. 2026-10-28에 풀린 글꼴과 줄 높이를 찍어 확인했다(`platform/fonts` 브랜치, 시험에 임시 출력): "en"은 Helvetica로 풀려 64px에서 줄 높이가 64(줄 간격 0)라 `> 64`를 못 넘었고, "ko"는 가가 있는 줄은 Apple SD Gothic Neo(줄 높이 48), 빈 줄은 목록 첫 글꼴이 없어 Helvetica(40)로 잡혀 줄 간격이 어긋났다. OS마다 그 OS에 있는 글꼴을 목록 앞에 두자 macOS에서 네 시험이 모두 통과했다.

**결과(SIMD):** aarch64에서 `Level::baseline()`은 `Neon`이다(NEON이 대상 기본 기능이라). 그래서 `raster::document_level`은 ARM에서 이미 NEON이다. 스칼라는 `force_support_fallback`의 `Level::fallback()`으로만 고를 수 있다.

| 비교 (4,194,304바이트) | 다른 바이트 |
|---|---|
| ARM 스칼라 대 x86 SSE4.2(Rosetta) | 0 |
| ARM 스칼라 대 x86 스칼라(Rosetta) | 0 |
| ARM NEON 대 ARM 스칼라 | 34,901(0.83%, 최대 차 5) |
| ARM NEON 대 x86 SSE4.2 | 34,901 |
| ARM NEON 1스레드 대 8스레드 | 0 |

ARM 1스레드 시간: 스칼라 441.6·442.9·466.5ms, NEON 370.0·371.0·373.3ms(약 16% 짧다). NEON 8스레드 70.6~72.3ms. Rosetta의 x86 시간은 번역 비용이 섞여 비교하지 않는다.

**결론:** ARM에서 NEON은 x86과 바이트가 다르고 스칼라는 같다. 차이는 NEON의 `mul_add`가 FMA(`vfmaq_f32`, 반올림 1회)이고 SSE4.2·스칼라는 곱한 뒤 더하는 것(반올림 2회) 때문이라고 본다(**가설**: `fearless_simd` 0.7.0 `generated/neon.rs`·`sse4_2.rs`·`fallback.rs`를 읽은 것, 연산마다 나눠 재지 않았다). 같은 PC 안에서 캔버스와 내보내기가 같다는 약속은 어느 수준이든 지켜진다(1·8스레드 같음). 이 장면은 앱의 fixture가 아니므로, 앱 렌더러로 같은 비교(`ugu-doc digest`)를 다시 해야 한다. 고른 안은 decisions.md 11절이다.

## 98. macOS에서 앱의 첫 실행 (2026-10-28)

**질문:** 1단계의 첫 변경(winit 입력, 트랙패드 제스처)으로 앱이 macOS에서 그리기·재생을 버티나. 사용자가 debug 빌드에서 큰 에어브러시와 우글거림 재생에 "렉이 엄청나다"고 했다.

**방법:** Apple M4 Mac, swap chain 3420×1902(`Bgra8Unorm`, Fifo), `platform/mac-window` 브랜치(커밋 전). 문서는 사용자가 그린 1024×768, 30프레임 재생. 사용자가 직접 조작했고, 수치는 앱 로그(`UGURUGU_LOG=debug`의 `frame ui_ms`·`rest_ms`, `playback frame rendered`·`shown`, 끝날 때의 `input to present-return latency`)에서 셌다. debug 실행은 `cargo run`(dev 프로필, 작업자 수 기본), release 실행은 `UGU_WORKER_THREADS=8`.

**결과:**

| 실행 | 프레임 | 프레임 시간(ui+rest) | 재생 프레임 렌더 | 입력→present 반환 p50·p95·최대 |
|---|---|---|---|---|
| debug, 그리기·재생 | 699 | 로그 수준이 info라 없음 | 없음 | 18.32·23.08·88.50ms |
| release, 그리기·재생 | 1,181 | 30ms 초과 1개(32.7ms), 보통 ui 0.3~0.5 + rest 0.5~0.8ms | 약 2ms | 1.92·17.77·293.61ms |
| release, 트랙패드 제스처·재생 | 1,085 | 20ms 초과 4개, 최대 31.7ms | 중앙값 2.1ms, 최대 16.5ms | 10.80·17.95·34.14ms |

release 첫 실행에서 재생 프레임이 보인 간격은 중앙값 40ms(25fps)였다. 270~950ms 간격 9번은 모두 재생 중에 획을 그은 동안이다(획이 끝나면 `pen-up shown` 뒤 `playback started`). 저장 확인 창이 떠 있는 동안 rest가 약 16ms인 것은 60Hz 화면의 vsync 대기다.

**결론:** release에서는 프레임과 재생이 제때 나온다. 사용자가 느낀 렉은 최적화하지 않은 debug 빌드 탓으로 본다(**가설**: debug 실행의 프레임 시간을 기록하지 않아 같은 방법으로 비교하지 못했다). 속도는 release로 본다. release 첫 실행의 최대 293.61ms가 어디서 났는지는 모른다. 최소화(`Occluded`) 동안 그리지 않게 한 변경 전후의 CPU는 아직 재지 않았다.

## 106. Shift 직선과 Alt+오른쪽 끌기의 Windows 확인 (2026-11-08)

**방법:** `401aa50`(PR #158 뒤 main)의 release 빌드로 Sandbox `gui.ps1`의 새 두 단계만 돌렸다(`-Only`, 합성 마우스·키보드, 창 1600×1000을 요청한 150% 화면, 확대율 65%). "Shift and a press join the last stroke"는 8px 획을 그은 뒤 포인터를 옮기고 멈춘 채 Shift를 눌러, 끝점과 누를 점 사이 가운데 12×12 칸의 어두운 화소를 Shift 전·Shift 동안(안내선)·누른 뒤(직선)·실행 취소 한 번 뒤에 센다. "Alt and a right-drag size the brush"는 크기 20에서 Alt+오른쪽 버튼으로 30px 끌고 크기 칸 값을 읽는다. Alt만 눌렀다 떼면 메뉴 막대가 키보드를 받는지(Enter로 파일 메뉴가 열리는지)를 대조로 먼저 본다.

**결과:**

| | 안내선(Shift 동안) | 직선 | 실행 취소 뒤 직선 / 첫 획 | 크기 끌기 | 끈 뒤 Alt를 떼면 메뉴 | Alt를 먼저 떼고 Esc | Alt를 쥔 채 Esc |
|---|---|---|---|---|---|---|---|
| `401aa50` | 0 | 75 | 0 / 60 | 20 → 128(80px 끌기, 한도) | 열리지 않음(Alt만은 열림) | 판정 못 함(한도) | 판정 못 함 |
| 고친 뒤 | 25 | 72 | 0 / 60 | 20 → 63, 놓은 뒤 63 | 열리지 않음(Alt만은 열림) | 63 → 106 → 63 | 63 → 106 → 106 |

두 실행 모두 끄는 동안 링이 누른 자리에 머물고 옆에 크기(예: "128 px")가 보였고, 끌기는 획을 남기지 않았다(제목에 `*` 없음).

**원인과 고침:** 캔버스의 Shift·Alt 상태(`Canvas::set_modifiers`)를 `render.rs`가 포인터 이벤트에서만 넣어, 포인터가 멈춰 있으면 Shift를 눌러도 다음 움직임까지 안내선이 없었다. 누를 때는 그 포인터 이벤트가 Shift를 실어 오므로 직선은 그려졌다. `ModifiersChanged`에서도 넣고 프레임을 그리게 했다. Alt를 쥔 채 Esc는 evidence.md 107절.

## 126. #187 검토에서 찾은 결함 다섯 묶음의 수정과 시험 (2026-11-14)

**환경:** 환경 절의 Windows PC 안의 WSL 2(Ubuntu 26.04.1, 커널 `6.18.58.1-microsoft-standard-WSL2`), Rust 1.99.0, debug 빌드. 빌드 폴더는 WSL 안(`CARGO_TARGET_DIR=$HOME/ugu-target`)에 두었다. `libfontconfig-dev`가 없어 `pkg-config`에 시스템의 `libfontconfig.so.1`만 가리키는 `.pc` 파일을 주었다(링크만 하고 헤더는 쓰지 않는다). 창을 띄우거나 펜·클립보드를 실제로 쓰지 않았다: 아래는 단위 시험이다.

**고친 것과 시험:**

- 펜이 근접할 때 마우스가 쥔 버튼(`winit_pointer.rs` `set_pen_in_proximity`): 버튼을 비우기만 하던 것을, 마지막 자리에서 버튼을 놓은 마우스 표본을 내게 했다. `forward_pointer_input`은 그 표본을 펜 표본 앞에 보낸다. 시험 `a_pen_arriving_lets_go_of_the_buttons_the_mouse_holds`.
- 복사가 실패한 뒤의 붙여넣기(`apps/ugurugu/src/clipboard.rs`): Linux의 `Stamp`를 "복사한 뒤 시스템 클립보드에 있던 이미지의 크기와 화소 해시"로 바꿨다. 복사가 닿았으면 우리 화소, 닿지 못했으면 그때 거기 있던 것(없으면 없음)이다. 붙여넣기는 늘 시스템 클립보드를 읽어 그것과 비교한다. 시험 `a_copy_that_was_not_shared_is_pasted_only_while_the_clipboard_holds_the_same`은 붙여넣기가 곧바로 붙이지 않고 읽기를 청하는지, 그대로라는 답에 붙이는지 본다.
- 런타임 폴더가 없을 때의 시작(`linux/instance.rs` `DocumentReceiver::install`): 폴더를 만들 수 없으면 오류 대신 듣지 않는 수신기를 돌려준다. 시험 `a_window_without_a_runtime_directory_still_starts`, 그리고 소유자·symlink·파일 검사를 보는 `a_runtime_directory_must_be_a_real_directory_of_this_user`.
- `.desktop`의 `MimeType`에서 이미지 형식을 뺐다(시험 없음, 파일 한 줄).
- 세션 끝(`linux/session.rs`): `ACTIVE_LISTENERS`를 `eventfd` 둘을 만든 뒤에 올리고, 물려받은 무시(`SIG_IGN`)는 그대로 두고, 처리기가 `errno`를 저장·복원한다. 시험 `a_session_end_that_could_not_start_leaves_sigterm_ending_the_process`(자식이 `RLIMIT_NOFILE`을 0으로 낮춰 `eventfd`를 실패시킨다)와 `a_sighup_the_process_was_started_to_ignore_stays_ignored`.

**결과:** `cargo test -p ugu-platform -p ugurugu --locked`가 `ugu-platform` 46개(1개 ignored), 앱 322개(6개 ignored)를 통과했다. 고치기 전 main(`6913cbd`)은 같은 방법으로 40개와 320개였다. `cargo clippy -p ugu-platform -p ugurugu --all-targets --locked -- -D warnings`는 경고가 없었다.

**고치기 전에 실패하는지:** 세션 끝의 두 시험은 고친 두 곳(`SIG_IGN` 검사, `ACTIVE_LISTENERS`를 올리는 자리)만 되돌린 코드에서 실패했다: 무시해야 할 SIGHUP에 자식이 SIGHUP으로 끝나며 복구 표시를 남겼고(`(Some(ExitStatus(1)), true)`), 시작에 실패한 뒤의 SIGTERM에 자식이 신호로 끝나지 않고 10초 뒤 정상 종료했다. 나머지 시험은 고치기 전 코드에 없는 함수·값을 쓰므로 그 코드에서는 컴파일되지 않는다. errno 저장·복원에는 시험이 없다.

**보지 않은 것:** 실제 Wayland·X11 세션에서의 동작 전부. 근접 때 놓는 마우스 표본이 X11의 펜 누름 경쟁(backlog B3-178 ①)을 점 하나로 끝내는지는 가설이다.

## 130. 3.6.3 출시와 macOS·Linux판 첫 발행 (2026-11-16·17)

**담은 것:** Windows 사용자에게 보이는 것은 #187의 두 가지(테마 "Same as system"과 도움말의 "file manager", 파일 대화상자를 열지 못했을 때의 안내)다. 나머지 #186~#193은 macOS·Linux 코드와 문서이고, Windows에 닿는 공용 변경은 표면 형식 선택(`present::choose_surface_format`)뿐인데 wgpu-hal 30.0.1 DX12의 형식 목록(`Bgra8UnormSrgb`, `Bgra8Unorm`, …)에서는 전과 같이 `Bgra8Unorm`을 고른다(코드로 확인).

**방법:** 판 번호, 릴리스 노트 첫 문단, `docs/README.md`의 판 목록만 바꾼 준비 커밋 `095f946`(PR #194)에 BUILDING.md의 검사(서식, `cargo deny`, `native_deps.py`, `check_docs.py`, `.ftl`, clippy, debug·release 시험 각 828개)를 macOS에서 돌려 실패가 없었다. Windows Sandbox(GUI·pointer·수용)는 돌리지 않았다: 이 출시는 Mac에서 준비했다.

**CI:** PR #194 실행 43833804931 약 5분 16초, main(`095f946`) 실행 43834584367 4분 52초, 둘 다 통과.

**출시:** 태그 `v3.6.3`(annotated, `095f946`) → `release-3.yml` 실행 43834654197 성공(14분 21초, macOS·Linux 빌드 job 포함). 그때의 workflow는 Windows만 발행해 `v3.6.3`에는 `Ugurugu-3.6.3-Windows-x64-Setup.exe`(23,983,670바이트)만, 본문 끝에 "What's Changed"(#184~#194)와 비교 링크가 붙었고 Latest다. `updates`에 `Ugurugu3-3.6.3-win-x64-full.nupkg`(16,418,358바이트)가 더해지고 `releases.win-x64.json`이 3.6.3을 가리킨다. 다운로드 배지 실행(43841544352)도 성공했다.

**macOS·Linux 더하기(2026-11-17):** 사용자가 그 릴리스에 두 판을 더하기로 했다. 같은 실행의 아티팩트 `macos-release`·`linux-release`를 받아, 빌드 메타데이터가 `095f946`·velopack 1.2.161이고 목록의 SHA256이 패키지와 같음을 보고, macOS zip을 이 Mac에서 풀어 `codesign --verify --deep --strict` 통과·판 3.6.3·arm64를 확인했다. AppImage 런타임은 libfuse를 정적으로 담고 있다(문자열로 확인). 그 뒤 손으로 올렸다: `updates`에 패키지(`Ugurugu3-3.6.3-osx-arm64-full.nupkg` 17,254,873바이트, `Ugurugu3-3.6.3-linux-x64-full.nupkg` 61,813,947바이트)를 먼저, 그다음 `RELEASES-*`·`assets.*.json`·빌드 메타데이터, 마지막에 `releases.osx-arm64.json`·`releases.linux-x64.json`. GitHub가 적은 digest가 받은 파일과 같았다. `v3.6.3`에는 `Ugurugu-3.6.3-macOS-arm64.zip`(16,787,611바이트)과 `Ugurugu-3.6.3-Linux-x64.AppImage`(62,581,240바이트)를 더하고, 본문을 macOS·Linux 절을 넣은 `release-notes/3.6.3.en.md`로 바꿨다. 같은 날 `release-3.yml`이 세 OS를 발행하게 고쳤다.

**보지 않은 것:** 받은 zip의 "그래도 열기"와 그 번들의 업데이트, AppImage의 업데이트, x64 AppImage를 실제 데스크톱에서 띄우기(B3-13).

## 131. Developer ID 서명·공증 dmg (2026-11-17)

출시 워크플로의 임시 keychain으로 서명·공증한 기록은 132절에 있다.

**방법:** 이 Mac(Apple M4)의 로그인 키체인에 개인 계정의 Developer ID Application 인증서를, `xcrun notarytool store-credentials`로 App Store Connect API 키 프로필을 두고 3.6.3 release 빌드를 `python3 tools/package_unix.py macos … --sign-identity "Developer ID Application" --notary-profile ugurugu-notary`로 쌌다(vpk 1.2.161). 그 dmg에 `tools/package_smoke_unix.py macos … --notarized`를 돌렸다.

**결과:** Velopack이 번들을 서명·공증하고 티켓을 붙였고(vpk 1.2.161을 디컴파일해 `OsxPackCommandRunner.CodeSign`이 `--notaryProfile`이 있으면 번들을 zip으로 보내 `notarytool submit --wait`, `stapler staple`, `spctl` 하는 것을 확인), 이어 dmg를 서명해 보낸 공증이 몇 분 만에 Accepted로 끝나 티켓이 붙었다. dmg는 17,745,996바이트(같은 빌드의 ad-hoc dmg 17,705,732바이트). `spctl`은 dmg(`--type open --context context:primary-signature`)와 꺼낸 앱(`--type execute`)을 모두 `accepted`, `source=Notarized Developer ID`로 받아들였고, `stapler validate`가 둘 다 통과했으며 앱이 GPU를 고를 때까지 떴다. 티켓을 붙인 번들에는 `Contents/CodeResources`가 더 생겨, 시험의 파일 목록이 공증된 번들에서 이를 기대하게 했다(전에는 이 단계에서 실패했다).

**보지 않은 것:** `release-3.yml`의 임시 keychain 경로(첫 태그에서 돈다), 브라우저로 내려받아 격리 속성이 붙은 dmg를 Finder에서 열기, ad-hoc 3.6.3에서 서명한 판으로의 업데이트.

## 132. 3.6.4 출시와 release-3.yml의 서명·공증 (2026-11-17)

**담은 것:** macOS판을 Developer ID로 서명하고 공증한 dmg로 낸다(#200). 릴리스 노트는 Windows와 Linux에 3.6.3과 달라진 것이 없다고 적는다. 준비 커밋은 `83f1db6`(PR #201).

**CI:** PR #200 실행 44025008514와 PR #201 실행 44027705181(4분 36초)이 통과한 뒤 #200, #201 순서로 main을 fast-forward했다. main(`83f1db6`) 실행 44038418842는 5분 32초에 통과했다. Windows Sandbox(GUI·pointer·수용)는 이 출시에서 돌리지 않았다.

**출시:** 태그 `v3.6.4`(annotated, `83f1db6`) → `release-3.yml` 실행 44039242395 성공(07:30:34 → 07:40:37 UTC, 10분 3초). `v3.6.4`에는 `Ugurugu-3.6.4-Windows-x64-Setup.exe`(23,983,549바이트), `Ugurugu-3.6.4-macOS-arm64.dmg`(17,748,015바이트), `Ugurugu-3.6.4-Linux-x64.AppImage`(62,581,240바이트)가 있고 본문 끝에 "What's Changed"와 비교 링크가 붙었다. `updates`에 `Ugurugu3-3.6.4-win-x64-full.nupkg`(16,418,237바이트), `-osx-arm64-`(17,251,813바이트), `-linux-x64-`(61,812,954바이트)가 더해졌고, 내려받은 `releases.win-x64.json`·`releases.osx-arm64.json`·`releases.linux-x64.json`이 모두 3.6.4를 가리킨다. 다운로드 배지 실행(44040531061)도 성공했다.

**서명·공증(실행 로그):** "Import the Developer ID and the notary key" 단계가 임시 keychain에 인증서를 넣고(`1 identity imported`) 공증 자격 증명을 확인했다(`Credentials validated`). "Package with Velopack, sign and notarize" 단계에서 번들 공증이 24초 만에 `Accepted`(07:38:29 → 07:38:53, id `e66cfb95-b1bd-423b-b731-77d4be822c16`)로 끝나 티켓이 붙었고, dmg 공증이 25초 만에 `Accepted`(07:39:15 → 07:39:40, id `175c27db-5004-4df3-8a50-1f20c7b4578c`)로 끝나 티켓이 붙었다. "Unpack and run" 단계(`package_smoke_unix.py … --notarized`)에서 `spctl`이 dmg와 꺼낸 앱을 `accepted`, `source=Notarized Developer ID`로 받아들였고 `stapler validate`가 둘 다 통과했으며, 앱이 판 3.6.4·커밋 `83f1db6`으로 GPU를 고를 때까지 떴다.

**보지 않은 것:** 브라우저로 내려받아 격리 속성이 붙은 dmg를 Finder에서 열기, ad-hoc 3.6.3에서 3.6.4로의 업데이트, AppImage의 업데이트, Windows 3.6.3에서 3.6.4로의 실제 업데이트(B3-13).

## 138. 값 막대와 틈 닫기 줄을 Sandbox에서 확인 (2026-11-25)

**질문:** 값 막대로 바꾼 줄(evidence.md 135절)에 숫자를 치는 gui 단계가 통과하는가. 틈 닫기 줄(evidence.md 136절)이 실행한 앱에서 페인트통을 바꾸는가. 밝은 테마에서 줄이 읽히는가.

**방법:** Windows Sandbox(150%, vGPU 끔), `74db175`의 release 빌드, `tools/sandbox/prepare.ps1 -Scenario gui -Only …`. 새 단계 "Close gaps keeps the bucket in an open outline"는 어두운 테마와 밝은 테마에서 각각, 확대 100%에 6px 잉크 펜으로 시작한 곳보다 16px 못 미쳐 끝나는 상자 둘을 그리고, 틈 닫기 20으로 왼쪽 상자를, 0으로 오른쪽 상자를 눌러 상자 안과 두 상자 아래의 40×40px에서 어두운 화소를 센다.

**결과:**

| 단계 | 결과 |
|---|---|
| An outline goes around what a layer shows | 통과 |
| Symmetry ruler | 통과 |
| Key opacity, pivot and onion settings | 통과 |
| Close gaps keeps the bucket in an open outline | 통과: 두 테마 모두 줄이 20, 0으로 읽히고, 20에서 안 1600 / 아래 0, 0에서 안 1600 / 아래 1600 |

네 단계가 든 실행은 Sandbox를 띄운 뒤 약 110초, 새 단계만 든 실행은 약 100초 걸렸다. 새 단계의 첫 실행은 1600×1000px 창(논리 1067×667)에서 실패했다: 그 높이에서는 페인트통 설정의 틈 닫기 줄이 도구 설정 묶음의 보이는 곳 아래에 있어 줄을 누르지 못했다(줄이 2로 남았다). 2700×1560px 창에서 통과했다. 화면은 사람이 본 것은 두 장이다: 밝은 테마의 페인트통 설정(막대의 채움과 이름·값이 읽힌다, 20에서 채운 상자는 틈의 안쪽 절반까지 찼다)과 어두운 테마의 펜 설정.

**결론과 코드 위치:** 값 막대의 숫자 입력과 틈 닫기 줄은 실행한 앱에서 동작한다. `tools/sandbox/gui.ps1`.

## 139. 레이어 그림 선택과 투명색을 실행한 앱에서 확인 (2026-11-25)

**질문:** PR #212의 두 기능이 실행한 앱에서 동작하는가. 시험은 세션과 캔버스, 단축키까지였다.

**방법:** 호스트에서 release 빌드를 설정·복구·로그 경로를 따로 두고 띄워, Claude의 컴퓨터 제어로 마우스와 키를 눌렀다(사용자가 2026-11-25에 호스트에서 해도 된다고 했다). 화면은 사람이 아니라 Claude가 스크린샷으로 봤다.

**결과:**

- 투명색: 굵은 잉크(16px)로 선 둘을 긋고 C를 누른 뒤 두 선을 가로질러 끌자 두 선이 끈 자리에서 끊겼다. 색 패널의 강조 테두리가 현재 색 칸에서 체크무늬 칸으로 옮겨 갔다.
- 레이어 그림 선택: `3d8045d`의 빌드에서 레이어 미리보기를 Ctrl+클릭하자 선택은 생기지 않고 그 레이어가 현재 레이어가 됐다(두 번 중 두 번). 같은 도구의 Shift+클릭은 캔버스에서 마지막 획에 직선을 이었으므로 수정 키는 앱에 닿는다. 원인: 줄은 클릭을 처리하는 프레임의 `input.modifiers`를 읽었는데 이것은 프레임 끝의 상태라, 버튼을 뗀 것과 같은 프레임에 Ctrl도 떼면 이미 꺼져 있다. `ui::layers::tests::ctrl_and_a_click_on_a_thumbnail_selects_the_drawing_and_keeps_the_layer`가 그 순서(버튼 뗌, 이어서 `ModifiersChanged`)로 재현한다: 고치기 전 실패, 버튼을 뗀 이벤트에 찍힌 수정 키를 읽게 한 뒤 통과.
- 고친 빌드: Ctrl+클릭으로 다른 레이어가 현재인 채 두 선의 둘레가 선택됐고, Ctrl+Alt+클릭으로 선택이 없어졌고, Ctrl+Shift+클릭으로 다시 생겼다(한 번씩).

**결론과 코드 위치:** 두 기능은 실행한 앱에서 동작한다. 수정 키를 프레임 끝의 상태로 읽으면 빠른 클릭에서 놓친다. `apps/ugurugu/src/ui/layers.rs` `click_modifiers`.

## 140. 3.7.0에 들어갈 변경의 검토와 고친 것 (2026-11-25)

**질문:** `v3.6.4`부터 `5f5bfa0`까지의 변경(#204, #206, #207, #212, #214)에 버그나 회귀가 있는가.

**방법:** 하위 에이전트(Claude Opus 5.5, effort medium)가 `git diff v3.6.4..main -- apps crates tools/ugu-doc`와 둘레의 코드를 읽고 의심 가는 곳은 임시 시험으로 확인했다(작업 트리는 그대로 두게 했다). 보고된 여섯 가지를 코드로 다시 읽고, 고친 것마다 고치기 전에 실패하는 시험을 먼저 썼다. 접근성 트리 전반, macOS 메뉴, 실제 펜 입력은 보지 않았다.

**결과:**

| 문제 | 재현(고치기 전) | 고친 뒤 | 시험 |
|---|---|---|---|
| 값을 정수로 두는 값 막대에서 Shift 끌기가 듣지 않음: 프레임마다 더한 몫이 호출한 쪽의 반올림에 버려진다 | 200pt 막대(0~100)를 프레임마다 3pt씩 60프레임 끌어도 50 그대로 | 59(180pt의 1/10) | `widgets::tests::shift_drags_a_bar_of_whole_numbers_a_tenth_as_fast` |
| 같은 막대의 방향키: 범위의 1/100이 반올림에 버려진다(틈 닫기 0~20) | 2에서 → 를 눌러도 2 | 3, ← 두 번에 1 | `an_arrow_key_moves_a_bar_of_whole_numbers_by_one` |
| 멈춘 캔버스에서 그리는 중 재생 키: 바로 재생을 시작하며 끌던 것을 끝낸다 | 획이 사라지고 재생 | 획이 들어간 뒤 재생, 끄는 중 두 번 누르면 그대로 | `canvas::tests::the_play_key_during_a_stroke_on_a_still_canvas_plays_once_it_is_drawn` |
| 투명색을 켠 채 지금 색과 같은 색을 고름: 색이 바뀐 것을 보고 끄고 있었다 | 색상환에서 검정을 눌러도 켜진 채 | 꺼짐 | `ui::color::tests::pressing_the_colour_it_already_is_chooses_it_over_the_transparent_one` |
| 레이어 그림 선택이 기다리는 사이 그 레이어를 지움 | "그룹에는 그릴 수 없습니다" 안내 | 안내 없음, 선택 없음 | `canvas::tests::selecting_the_drawing_of_a_layer_removed_meanwhile_does_nothing` |

고치지 않은 것 둘:

- 틈 닫기의 작은 조각(B3-215). `rooms(4)`의 통로에 (40, 24)를 열고 gap 3으로 (40, 22)를 누르면 43화소([35, 20, 11, 5])만 남는다(불룩한 곳이 없으면 가까운 방 1048화소). 누른 조각도 여유가 있어야 시작점이 되게 바꾸면 이 경우는 방을 채우지만, 6×6 테두리에 안쪽 4×4, 오른쪽에 1px 틈이 난 상자를 gap 2로 누를 때 17화소(상자와 틈의 화소)가 아니라 캔버스 1181화소가 된다. 그래서 그 변경은 넣지 않았고 뒤의 경우를 시험으로 남겼다.
- 레이어 그림 선택이 숨긴 레이어, 이 프레임에 나오지 않는 셀, 클리핑에 가려진 부분도 고른다. 동작은 두고 릴리스 노트와 decisions.md의 표현을 "그려진 것"으로 고쳤다.

문제를 찾지 못한 곳(하위 에이전트의 보고): 새 C 키와 다른 단축키·글자 입력, 설정 파일 읽기, 투명색과 대칭자·픽셀 모드·페이드·펜의 지우개 끝, 틈 닫기의 캔버스 가장자리와 색인 범위.

**결론과 코드 위치:** 다섯 가지를 고쳤고 하나는 B3-215로 남겼다. `apps/ugurugu/src/widgets.rs` `ValueBar::show`, `apps/ugurugu/src/canvas.rs` `toggle_playback`·`fill_area`, `crates/ugu-session/src/tools.rs` `Tools::choose_color`.

## 141. 3.7.0 출시 전 Sandbox 실행 (2026-11-25)

**질문:** 3.7.0으로 낼 빌드가 gui, pointer, accept 시나리오를 통과하는가.

**방법:** Windows Sandbox(150%, vGPU 끔), release 빌드, `tools/sandbox/prepare.ps1`. Sandbox는 결과의 마지막 줄을 본 뒤 `wsb stop`으로 닫았다.

**결과:**

| 실행 | 빌드 | 결과 | 걸린 시간 |
|---|---|---|---|
| gui 전체 | `3d8045d` | 44단계 중 43 통과. 실패: "A wide brush keeps up with the pointer" | 42분 |
| gui 전체 | `fa23930` | 44단계 중 42 통과. 실패: 위 단계와 "Fade narrows a stroke and ends it" | 43분 |
| 위 두 단계만 | `fa23930` | 넓은 브러시 통과(512px 잉크 펜 33·32·7ms, 에어브러시 31·8·32ms), 페이드 실패 | 약 3분 |
| 페이드 단계만, 한 번씩 | `3d8045d`, `5f5bfa0`, `7a6da9e`, `e38e40e`, `9826691` | 모두 통과 | 각 약 100초 |
| 페이드 단계만, 두 번 | `fa23930`(다시 빌드) | 둘 다 통과 | 각 약 100초 |
| pointer | `fa23930` | 13/13 | 약 1분 |
| accept | `fa23930` | 11/11 | 약 3분 |

페이드 단계가 4px 기둥에서 센 어두운 화소(30px, 160px, 270px 지점): 통과한 아홉 번은 84~88, 40~48, 4~12, 실패한 두 번은 87·82, 28·28, 0·0이다. 실패한 화면의 획은 시작에서 약 220px에서 끝난다(통과한 화면은 약 300px). 실패한 두 번과 통과한 두 번이 같은 커밋이고, 그 사이의 커밋 다섯도 통과했으므로 #215의 변경으로 생긴 것이라고 볼 근거가 없다. 원인은 찾지 못했다(B3-165).

넓은 브러시 단계는 전체 실행에서만 실패했다: 캔버스 크기 창에 폭과 높이 4096이 들어간 채 OK 뒤에도 열려 있었다. 호스트에서 같은 조작(편집 > 캔버스 크기 변경, 폭과 높이에 4096과 Enter, OK 클릭)을 Claude의 컴퓨터 제어로 한 번 했을 때는 창이 닫히고 캔버스가 정사각형이 됐다(B3-216).

**결론:** pointer와 accept는 통과했다. gui는 전체 실행에서 두 단계가 실패했고 둘 다 단독 실행에서는 통과한 적이 있다: 넓은 브러시는 한 번 중 한 번, 페이드는 아홉 번 중 일곱 번(`fa23930`만으로는 네 번 중 두 번). 두 실패의 원인은 모른다.

## 142. Sandbox에서 그은 획에 되돌아가는 이동이 섞임 (2026-11-25)

**질문:** "Fade narrows a stroke and ends it"가 같은 빌드에서 통과하기도 실패하기도 하는 까닭은 무엇인가(141절: 페이드 300px의 획이 약 220px에서 끝남). 앱이 획을 짧게 그리는가, 입력이 다른가.

**방법:** Windows Sandbox(150%), `fa23930`에 아래 둘을 더한 빌드. 단계가 그은 획은 앱이 3초 뒤 쓰는 복구 파일에서 `ugu-doc strokes`로 읽었다(점의 수, 점 사이 거리의 합, x의 범위; `UGU_POINTS`를 두면 점을 모두 적는다). 포인터 입력은 `UGURUGU_LOG=…,ugu_win=trace`로 `Shared::mouse_samples`가 프레임마다 적는 `mouse frame` 줄(이번 프레임의 위치와 시각, 지난 프레임의 항목, `GetMouseMovePointsEx` 버퍼의 앞 여섯 항목)로 봤다. 단계의 끌기는 `mouse_event` 절대 이동 150번(4px씩, 약 16ms 간격)이다.

**결과:**

- 일곱 번 그은 획은 모두 x 199~799, y 383의 곧은 선인데 점 사이 거리의 합이 600, 608, 624, 640, 640, 640, 680px였다. 한 획의 점을 보면 … 371, 375, 371, 379 …처럼 한 걸음 전의 위치가 다시 나온다(680px인 획에서 여덟 번).
- 추적 로그: 끄는 동안 811(94531ms) 프레임 다음에 807(94531ms) 프레임이 왔고, 그때 Windows의 이동 버퍼가 [807@94531, 811@94531, 807@94515, 803@94500, …]이다. 돌아간 이동은 Windows가 기록한 입력이고 앱이 되찾은 이동(`recovered`)이 아니다. 이런 프레임의 간격은 531, 531, 235ms였다.
- 앱에는 커서를 옮기는 코드가 없고(`SetCursorPos`, `SendInput`, `mouse_event`를 부르지 않는다), 단계의 끌기는 늘어나는 위치만 보낸다.
- 실패한 두 번의 획은 남아 있지 않다. 돌아간 이동이 페이드 구간(처음 300px)에 얼마나 들었는지는 그래서 재지 못했다.

**고친 것:** 단계는 페이드 획을 416px, 13번의 이동으로 긋고(약 0.2초, 돌아가는 이동의 간격보다 짧다), 복구 파일의 획에서 점 사이 거리의 합이 x 범위보다 0.5px 넘게 길면 취소하고 다시 긋는다(10번까지). 고친 단계는 세 번 통과했다: 4px 기둥의 어두운 화소가 30px에서 84·88·88, 160px에서 44·44·44, 270px에서 9·8·9이고(141절의 통과한 아홉 번은 160px에서 40~48, 270px에서 4~12), 세 번째 실행은 첫 획에 돌아간 이동이 있어 두 번째 획으로 쟀다. 그 세 실행의 로그에서 끌기 중 돌아간 이동은 5, 2, 5번이었다.

**결론과 코드 위치:** 획이 일찍 끝난 것은 Sandbox가 넣은 이동으로 경로가 길어져서이고, 앱은 받은 입력을 그대로 그렸다. 누가 그 이동을 넣는지와 호스트의 실제 장치에서도 생기는지는 모른다(B3-165). `tools/sandbox/gui.ps1` "Fade narrows a stroke and ends it", `tools/ugu-doc/src/main.rs` `strokes`, `crates/ugu-win/src/pointer.rs` `mouse_samples`.

## 143. gui 전체 실행에서 넓은 브러시 단계가 실패하는 까닭 (2026-11-25)

**질문:** "A wide brush keeps up with the pointer"는 왜 gui 전체 실행에서만 실패하는가(141절: 캔버스 크기 창에 4096을 넣고 OK를 누른 뒤에도 창이 열려 있고 종이가 715×536).

**방법:** Windows Sandbox(150%), `974422d`의 release 빌드. 단계에 OK를 누르기 직전과 0.3초 뒤의 화면, 이름이 OK인 요소의 자리를 남기는 줄을 넣어(저장소에는 넣지 않았다) 그 단계만, 앞 단계와 둘, 앞의 다섯 단계와 여섯, 전체로 돌렸다. 그다음 단계가 1초를 기다리는 대신 종이가 정사각형이 될 때까지(0.5초마다, 30초까지) 보고 걸린 시간을 적게 바꿔 그 단계만과 전체로 돌렸다.

**결과:**

- 이름이 OK인 요소는 하나뿐이고(버튼, 2305,1045 108×42, 켜짐) 스크립트는 그 가운데를 눌렀다.
- 실패한 전체 실행에서 누르기 전 화면은 제목이 "Untitled", 0.3초 뒤는 "Untitled*"이고 옛 종이 자리가 어둡게, 창은 아직 열린 채로 보인다: 누름은 들어갔고 문서는 바뀌었으며 화면이 아직 새 캔버스를 그리지 않았다.
- OK 뒤 종이가 정사각형(1219×1219)으로 보이기까지(0.5초 간격으로 봄):

| 실행 | 잉크 펜의 앱 | 에어브러시의 앱 |
|---|---|---|
| 그 단계만 | 1061ms | 963ms |
| 전체 | 3654ms | 926ms |

- 두 단계만, 여섯 단계만 돌린 실행은 통과했다(화면을 남기는 줄이 누르기 앞뒤에 시간을 더한다).
- 기다리게 바꾼 전체 실행은 44단계 중 43단계 통과로, 이 단계가 다른 까닭으로 실패했다: 에어브러시 512px의 획 끝이 보이기까지 168·35·26ms(한도 150ms), 잉크 펜은 52·30·56ms. 그 단계만 돌린 실행은 잉크 펜 31·29·5ms, 에어브러시 31·35·17ms였다.

**결론:** 단계가 실패한 것은 OK가 듣지 않아서가 아니라, 정해 둔 1초가 그 단계만 돌려도 빠듯하고(약 1.0초) 전체 실행의 그 무렵에는 모자랐기 때문이다(3.7초). 전체 실행에서 그때 왜 세 배 넘게 느린지, 획 끝이 한 번 168ms 걸린 것이 같은 까닭인지는 모른다(B3-216). 호스트의 값은 재지 않았다. `tools/sandbox/gui.ps1`.

## 146. `5f3024b`의 gui 전체 실행과 넓은 브러시 단계의 로그 (2026-11-26)

**질문:** #220의 입력 수정 뒤에도 gui 전체가 통과하는가. 전체 실행에서 넓은 브러시 단계의 첫 앱이 캔버스를 4096²으로 바꾼 뒤 늦게 보이는 시간(143절)은 어디에서 쓰이는가.

**방법:** Windows Sandbox(150%), `5f3024b`의 release 빌드, `tools/sandbox/prepare.ps1 -Scenario gui`로 전체를 한 번. 넓은 브러시 단계가 남긴 앱 로그 둘(`wide-brush-Ink-Pen.log`, `wide-brush-Soft-Airbrush.log`, debug 수준)과 결과의 부하 값을 읽었다. pointer와 accept는 다시 돌리지 않았다.

**결과:**

- 44단계 모두 통과했다(17:27 시작, 18:12 끝).
- 넓은 브러시 단계는 시작 약 11분 뒤(17:38)에 돌았다.

| | 잉크 펜의 앱 | 에어브러시의 앱 |
|---|---|---|
| OK 뒤 종이가 정사각형으로 보이기까지 | 2751ms | 942ms |
| 4096² 전체를 처음 올린 프레임의 `rest_ms` | 2112.3 | 58.4 |
| 획 끝이 보이기까지 (한도 150ms) | 73·40·60ms | 24·101·96ms |
| `pen-up shown` | 16.0·14.3·15.1ms | 24.5·29.0·25.8ms |
| 단계 앞뒤의 여유 메모리 | 1943 → 1754MB | 1753 → 1761MB |
| 앱이 쥔 메모리 | 250MB | 239MB |
| 그동안 쓴 CPU 초 | ugurugu 3.9, powershell 1.6 | ugurugu 1.6, powershell 1.3 |

- 잉크 펜의 앱에서 `canvas uploaded rect=[0, 0, 4096, 4096]` 바로 다음 `frame` 줄이 `rest_ms=2112.3`이고, 그 앞의 `canvas split rendered`는 21.0ms였다. 같은 앱이 그 뒤에 4096² 전체를 올린 세 번(획을 되돌릴 때)에는 20ms를 넘는 `rest_ms`가 없다.
- 30초 뒤에 새로 뜬 에어브러시의 앱에서는 같은 프레임이 58.4ms였고, 그 로그에서 20ms를 넘는 `rest_ms`는 넷(58.4, 59.9, 71.3, 71.4)이다.
- 두 앱 모두 어댑터는 `NVIDIA GeForce RTX 5080 (DiscreteGpu, Dx12)`로 적혔다(.wsb는 vGPU를 끈다).

**결론:** `5f3024b`는 gui 전체를 통과했다. 늦게 보이는 시간은 Sandbox 전체가 느려서가 아니라 앱의 한 프레임에서 쓰인다: 그 단계의 첫 앱이 4096² 캔버스를 처음 올린 프레임의 UI 뒤 구간이 2.1초였고, 나머지 약 0.6~0.9초는 두 앱에 공통이다. 문서를 그리는 시간(21ms)은 아니다. 그 프레임 안에서 올리기, 그리기, present 중 어디인지는 로그가 나누지 않아 모른다. 같은 단계의 두 번째 앱과 같은 앱의 다음 올리기는 빠르므로, 그 크기의 텍스처와 올리기 버퍼를 그 Sandbox에서 처음 잡을 때의 비용이라는 것은 가설이다. 그 단계만 돌린 실행(143절, 1061ms)의 `rest_ms`와 호스트의 값은 재지 않았다. `tools/sandbox/gui.ps1`.

## 147. `v3.7.0`의 릴리스 실행이 권고 검사에서 멈춤 (2026-11-26)

**질문:** 태그 `v3.7.0`의 릴리스 실행은 왜 실패했고, 그 권고들은 앱에 해당하는가.

**방법:** 실행 45790148769의 실패한 단계 로그, 로컬 `cargo deny check advisories`(같은 날의 권고 DB), `cargo tree -p ugurugu -i zip@8.6.0 -e features --locked`, crates.io의 Velopack 1.2.161 소스에서 `ZipStreamReader`·`read_zipfile_from_stream`·`extract(` 검색.

**결과:**

- 실행은 18:14에 시작해 27초 뒤 "Verify release source"의 "Check dependency advisories"에서 끝났다. 빌드 셋과 게시는 건너뛰어져 릴리스와 `updates` 피드에 올라간 것이 없다. 같은 커밋 `5f3024b`의 main CI(45730694368)는 통과했었다: CI의 `cargo deny`는 권고를 빼고 돈다(`check bans licenses sources`, `BUILDING.md`).
- CI 로그에 보인 것은 zip 8.6.0의 RUSTSEC-2026-0547·0548이고, 로컬 검사에서는 그 둘을 허용한 뒤 url 2.5.8의 RUSTSEC-2026-0592와 zip 8.6.0의 0545·0546이 더 나왔다.
- url은 Velopack 1.2.161만 쓰고(`cargo tree -i url`), 2.5.9로 올라간다(`form_urlencoded` 1.2.3과 함께).
- zip 8.6.0에 켜진 기능은 `deflate`, `deflate-flate2`, `deflate-flate2-zlib-rs`, `deflate-zopfli`, `flate2`, `_deflate-any`뿐이다: 0545의 `aes-crypto`와 0547의 `legacy-zip`은 없다.
- Velopack 1.2.161의 `src`에서 zip을 쓰는 곳은 `app.rs`의 `ZipWriter`와 `bundle.rs`의 `ZipArchive`뿐이고, `ZipStreamReader`·`read_zipfile_from_stream`(0548)과 `extract(`(0546) 호출은 없다.
- url을 올리고 넷을 허용한 뒤 `cargo deny --locked check`는 advisories, bans, licenses, sources 모두 ok였다.

**결론:** 실패는 CI가 통과한 뒤에 올라온 권고 때문이고, 태그 전에 권고 검사를 로컬에서 돌리지 않아 태그 뒤에야 드러났다. zip의 넷은 앱이 쓰는 코드에 닿지 않아 B3-145의 앞선 넷과 같이 허용했고, url은 고친 판으로 올렸다. `v3.7.0`은 옮길 수 없어 릴리스 없이 남고, 수정은 3.7.1로 나간다. 태그 전에 `cargo deny --locked check advisories`를 돌리는 것을 `BUILDING.md`에 적었다. `deny.toml`, `Cargo.lock`.

## 150. 3.7.2 검토 수정의 화면 확인 (2026-12-01)

**방법:** Windows Sandbox, `pre-3.7.2` 가지(main `fabbfed` 위)의 release, gui.ps1의 "A locked layer refuses edits and stays locked when saved"와 "An image brush tip from the layer"를 `-Only`로(약 6분). 두 단계에 #230의 수정을 보는 검사를 더했다.

**결과:** 둘 다 통과.
- 잠긴 레이어에서 Ctrl+A·Ctrl+C로 복사한 뒤, 잠근 그룹 안의 레이어를 골라 Ctrl+V: 상태 표시줄에 "The clipboard content could not be pasted. The layer, or a group holding it, is locked."가 나오고 레이어 이름은 두 개 그대로였다(스크린샷으로도 Group 1·Layer 2·Layer 1뿐).
- 내 브러시 메뉴에서 "브러시 지우기"를 누르고 Esc로 닫은 뒤 다시 열면 이름 칸과 "브러시 지우기"가 보이고 확인 단추는 없었다. 그 뒤 지우기·확인으로 지워졌다.
- 나머지 검사(잠금 표시·거절·저장, 팁 각도·획 따라 돌기·이름 바꾸기)는 evidence.md 149절과 같은 값으로 통과했다(0° 80, 90° 450, 획 따라 92, 그리는 중 88).

대기 중인 변형을 둔 채 브러시 팁을 등록하는 것과 채운 도형·이미지 팁의 경계 상자는 headless 시험(`canvas::brush_tip`, `ugu-session`, `ugu-render` `dab`)으로만 보았다.

## 154. 3.7.3 이후 변경의 회귀 확인 (2026-12-05)

뒤 변경을 넣어 다시 돌린 비교는 157절에 있다.

**질문:** 3.7.3 뒤에 더한 필터 레이어·그라데이션 도구·패턴(`a4d2227`까지)이 그것을 쓰지 않는 문서의 화소·속도와 3.7.3과의 파일 호환을 바꿨는가. 새 기능은 스레드 수와 상관없이 같은 화소를 그리는가.

**방법:** Apple M4(10코어) macOS 27.2.1, Rust 1.99.0 release. `v3.7.3`과 `a4d2227`을 작업 트리 둘에 꺼내 각각 `ugu-doc`을 빌드했다.

- 화소: 3.7.3의 `ugu-doc`으로 fixture ①~⑤와, 거기서 만든 다섯(`outline ② all 3`, `fade ③ 40`, `reframe ② both`, `animate ① 3 4`, `fills ③`)을 썼다. 두 판의 `digest <file> 8`(모든 프레임, 원래 크기·1/2·1/4)을 견줬다. `tip ④ 30 true`는 ④에 에어브러시 획이 없어 ④와 같은 파일이 되었으므로, 이미지 팁은 `tip ② 30 true`(에어브러시 획 336개)로 따로 견줬다.
- 호환: `a4d2227`이 새 기능 없이 다시 쓴 파일(`pen-only ②`, `outline ③ all 2`)을 3.7.3의 `info`·`digest`로 읽었다. 필터·그라데이션·패턴이 있는 파일(`filter map|tone`, `gradient linear|radial|diffused`, `pattern`)은 3.7.3의 `info`로 열었다.
- 스레드: 새 기능 문서 열(필터 넷, 그라데이션 셋, 패턴 셋)과 새 기능 없이 다시 쓴 둘, 애니메이션 문서와 ④의 `digest`를 1·3·8스레드로 견줬다.
- 시간: `ugu-doc render <file> 8`의 composite p50, 획 뒤 split p50, 프레임(8스레드, "then per frame") p50을 두 판으로 번갈아 3번 쟀다.
- PR #261(`4819d48`)의 수정 뒤, 3.7.3이 쓴 다섯(애니메이션, 외곽선, 채우기, ④, ②의 이미지 팁)의 digest를 3.7.3과, 필터·그라데이션 문서 다섯과 ②의 이미지 팁 문서의 digest를 1·8스레드끼리 다시 견줬다.

**결과:**

- 3.7.3이 쓴 10개 문서의 digest가 두 판에서 모두 같다. `4819d48`에서 다시 잰 다섯(이미지 팁 포함)도 같다.
- `a4d2227`이 새 기능 없이 쓴 파일은 3.7.3이 열고 digest도 같다. 필터·그라데이션·패턴이 있는 파일은 3.7.3이 "made by a newer version of Ugurugu (feature filter-layer)"(`gradient-op`, `pattern`)로 거절한다.
- 스레드 수를 바꿔도 견준 문서의 digest가 모두 같다. `4819d48`의 여섯도 같다.

| 문서 | 판 | composite | 획 뒤 split | 프레임(8스레드) |
|---|---|---|---|---|
| ② 2048², 16레이어 | 3.7.3 | 14.2~15.5 | 18.5~19.5 | 55.2~60.3 |
| | `a4d2227` | 14.8~15.0 | 18.6~18.8 | 58.1~58.9 |
| ③ 2048², 4레이어 | 3.7.3 | 4.5~4.7 | 11.3~11.6 | 34.5~34.8 |
| | `a4d2227` | 4.4~4.7 | 11.4~11.8 | 34.1~35.3 |
| ⑤ 4096², 6레이어 | 3.7.3 | 29.9~35.1 | 47.7~97.7 | 115.4~137.2 |
| | `a4d2227` | 29.8~34.8 | 48.2~56.8 | 116.7~136.9 |
| ① 애니메이션(1024², 5레이어, `animate 3 4`) | 3.7.3 | 1.6 | 3.2~3.3 | 3.9 |
| | `a4d2227` | 1.5 | 3.2~3.5 | 3.8~3.9 |

(ms, 3번의 p50)

**결론:** 새 기능을 쓰지 않는 문서는 3.7.3과 같은 바이트를 그리고, 잰 시간은 두 판의 범위가 겹친다. ⑤는 두 판 모두 흔들림이 커서 5% 안팎의 차이는 가려내지 못한다. 3.7.3과 파일을 주고받는 것은 새 기능이 있을 때만 막힌다. 앱 화면과 GPU 표시는 보지 않았다.

## 157. 3.8.1 출시 전 회귀 재확인 (2026-12-05)

**질문:** 154절 뒤에 들어간 변경(PR #263·#264·#265, `3e12b9a`까지)이 3.7.3과의 화소·파일 호환과 스레드 간 같음을 바꿨는가.

**방법:** 154절과 같다. Apple M4(10코어) macOS 27.2.1, Rust 1.99.0 release, `v3.7.3`과 `3e12b9a`의 작업 트리에서 각각 `ugu-doc`을 빌드했다. 3.7.3으로 fixture ①~⑤와 `outline ② all 3`·`fade ③ 40`·`reframe ② both`·`animate ① 3 4`·`fills ③`·`tip ② 30 true`를 만들어 두 판의 `digest <file> 8`을 견줬다. `3e12b9a`가 새 기능 없이 쓴 `pen-only ②`·`outline ③ all 2`를 3.7.3의 `info`·`digest`로, 새 기능 파일 여섯(`filter map|tone`, `gradient linear|radial|diffused`, `pattern`)을 3.7.3의 `info`로 열었다. 그 여덟의 `digest`를 1·3·8스레드로 견줬다. `UGU_WORKER_THREADS=8 ugu-doc render ② 8`을 두 판 번갈아 5번 쟀다.

**결과:**

- 3.7.3이 쓴 11개 문서의 digest가 두 판에서 같다.
- 새 기능 없이 쓴 둘은 3.7.3이 열고 digest도 같다. 새 기능 파일 여섯은 3.7.3이 "made by a newer version of Ugurugu"(`filter-layer`·`gradient-op`·`pattern`)로 거절한다.
- 여덟 파일의 digest가 1·3·8스레드에서 같다.

| 판 | composite p50 | 프레임 p50(8스레드) |
|---|---|---|
| 3.7.3 | 13.4~16.0 | 52.7~61.5 |
| `3e12b9a` | 14.8~16.0 | 58.8~62.6 |

(ms, 5번)

**결론:** 3.7.3이 쓴 문서는 같은 바이트를 그리고, 파일 호환은 새 기능이 있을 때만 막힌다. 시간은 두 판의 범위가 겹친다. 3.7.3의 낮은 값(52.7·54.9)은 각각 한 번씩이라 차이인지 흔들림인지 가려내지 못했다. ② 밖의 문서 시간, 앱 화면과 GPU 표시는 보지 않았다.
