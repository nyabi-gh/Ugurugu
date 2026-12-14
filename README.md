<p align="center">
  <img src="resources/icons/Ugurugu.png" width="112" alt="Ugurugu 앱 아이콘">
</p>

<h1 align="center">Ugurugu</h1>

<p align="center">
  그림이 우글우글 움직이는 드로잉 앱입니다.
</p>

<p align="center">
  <a href="https://github.com/nyabi-gh/Ugurugu/releases/latest"><img src="https://img.shields.io/github/v/release/nyabi-gh/Ugurugu?style=flat-square&color=ffc94a" alt="Latest release"></a>
  <a href="https://github.com/nyabi-gh/Ugurugu/releases"><img src="https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2Fnyabi-gh%2FUgurugu%2Fdownload-badge%2Fdownloads.json&style=flat-square" alt="Downloads"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-ffc94a?style=flat-square" alt="License"></a>
</p>

<p align="center"><b>KR</b> · <a href="README.en.md">EN</a> · <a href="README.ja.md">JP</a></p>

선을 긋기만 하면 손그림 애니메이션처럼 살아서 꿈틀거립니다.
움직이는 그림은 GIF나 WebP로 저장해 어디든 올릴 수 있어요.

> [!NOTE]
> macOS·Linux판은 3.6.3에서 처음 나왔습니다. 실제 펜 태블릿으로는 아직 충분히 시험하지 못했으니, 이상한 점이 있으면 알려 주세요.
> 2.1.0 이후에 저장한 `.ugu` 파일은 Ugurugu 3에서 열 수 있습니다. 그보다 오래된 파일은 [2.2.13](https://github.com/nyabi-gh/Ugurugu/releases/tag/v2.2.13)에서 한 번 다시 저장해 주세요.

## 다운로드

[최신 릴리스](https://github.com/nyabi-gh/Ugurugu/releases/latest)에서 내 컴퓨터에 맞는 파일을 받으세요.

| 플랫폼 | 지원 환경 |
| --- | --- |
| Windows | Windows 10 이상, 64비트 |
| macOS | macOS 14 이상, Apple Silicon |
| Linux | 64비트(x86_64), glibc 2.35 이상(Ubuntu 22.04 이후 등), X11 또는 Wayland, Vulkan 드라이버 |

- **Windows**: 설치할 때 "Windows의 PC 보호" 창이 뜨면 **추가 정보 → 실행**을 누르면 됩니다.
- **macOS**: dmg를 열고 `Ugurugu 3.app`을 응용 프로그램 폴더로 끌어 옮깁니다. 단축키의 `Ctrl`은 macOS에서 `⌘`입니다.
- **Linux**: 받은 파일에 실행 권한을 주고(`chmod +x Ugurugu-*.AppImage`) 실행합니다.

세 판 모두 새 판이 나오면 앱이 스스로 알려 줍니다.

## 처음 시작하기

1. 브러시를 골라 선을 그립니다.
2. **우글거림** 패널에서 움직임을 고르고 재생 버튼을 누릅니다.
3. **파일 → 저장**으로 편집할 `.ugurugu` 원본을 남깁니다.
4. **파일** 메뉴에서 GIF나 WebP로 내보냅니다.

[한국어 사용 설명서](docs/manual/ko/README.md)에서 [꽃만 흔들리게 그리기](docs/manual/ko/README.md#움직이는-꽃), [튀는 공 만들기](docs/manual/ko/README.md#튀는-공), [투명 배경으로 내보내기](docs/manual/ko/README.md#내보내기)를 따라 해 보세요. 앱에서는 도움말 메뉴(기본 F1)에서 본문과 현재 단축키를 검색할 수 있습니다.

**3.9.2에서 달라진 점** · 그리던 도구를 그대로 두고 Ctrl+클릭(macOS는 ⌘+클릭)으로 그림의 레이어를 선택하세요. **레이어 컬러**에서 어두운 색과 밝은 색을 지정하면 원본과 투명도는 그대로 두고 색을 바꿀 수 있습니다. 이 효과를 켜고 저장한 파일은 3.9.1 이하에서 열 수 없습니다. [변경 사항(영문)](release-notes/3.9.2.en.md)

**선을 매끄럽게 그리려면** 브러시를 선택하고 F5로 도구 설정을 열어 **손떨림 보정**을 높여 보세요. 빠른 선에서 펜이 늦게 따라오면 **속도에 따라 조절**을 켜세요.

## 이런 걸 할 수 있어요

- **우글거림** — 움직임의 세기와 느낌을 고르고, 레이어마다 따로 움직이거나 멈출 수 있습니다.
- **애니메이션** — 레이어에 키를 넣어 옮기고 돌리고 키우거나, 애니메이션 폴더로 프레임마다 새로 그립니다(애니메이션 → 애니메이션 도구).
- **그리기** — 펜·마커·에어브러시·스프레이·색 혼합 브러시와 필압 커브, 시작/끝 테이퍼, 직선·도형, 그라데이션, 다각형·선택 펜, 선화 인식 에워싸고 칠하기, 영역 확대/축소, 자유 변형, 글자.
- **레이어와 필터** — 18종 합성 모드, 비파괴 레이어 마스크, 레이어 컬러·외곽선, 색조·채도·명도/밝기·대비/레벨/톤 커브/컬러 밸런스/가우시안 블러/그라데이션 맵/스크린톤 필터 레이어.
- **픽셀 아트** — 픽셀 모드로 또렷한 도트 그림을 그리고 크게 키워 내보낼 수 있습니다.
- **작업 편의와 PSD** — 컬러 세트, 작업 내역, 서브 뷰 패널과 다중 탭 작업, 그리고 `.psd` 파일 가져오기·내보내기를 지원합니다.
- **내 마음대로** — 패널 배치, 밝은·어두운 테마, 단축키와 수식키 설정을 바꿀 수 있고, 복구 자료가 남아 있으면 다음 실행 때 작업을 복구할 수 있습니다.

설정은 **편집 → 설정**(`Ctrl+K`)에 있습니다. macOS에서는 앱 메뉴(`⌘K`)에 있습니다.

## 자주 쓰는 단축키 (기본 설정인 클립 스튜디오 페인트 방식)

| 키 | 동작 |
| --- | --- |
| `B` · `P` / `E` | 브러시 / 지우개 |
| `M` / `Ctrl+T` | 선택 / 선택한 부분 변형 (선택이 없으면 현재 페인트 레이어의 그림 전체) |
| `Space` + 드래그, 스크롤 | 캔버스 이동, 확대·축소 |
| `Ctrl+Z` / `Ctrl+Y` | 실행 취소 / 다시 실행 |
| `I` 또는 `Alt` + 클릭 | 색 가져오기 |

기본 설정에서 P는 브러시입니다. 재생 버튼을 누르거나 **설정 → 단축키**에서 재생 키를 지정하세요. 예전처럼 P로 재생하려면 기본 단축키를 **Ugurugu**로 바꾸세요. 직접 지정한 키는 유지됩니다. [두 방식 비교](docs/manual/ko/README.md#단축키)

## 문제가 생기면

[GitHub 이슈](https://github.com/nyabi-gh/Ugurugu/issues)에 무엇을 하다 어떤 일이
생겼는지 적어 주세요. **설정 → 정보**의 진단 정보와 로그를 함께 붙여 주시면
빨리 고칠 수 있습니다.

보안 문제는 [SECURITY.md](SECURITY.md)에 따라 비공개로 제보해 주세요.

## 크레딧과 라이선스

- App icon artwork by seuppi

Copyright (C) 2026 Nyabi (nyabi-gh). [GPL-3.0-or-later](LICENSE)로 배포합니다.
소스 빌드는 [BUILDING.md](BUILDING.md), 기여 방법은 [CONTRIBUTING.md](CONTRIBUTING.md)를 보세요.
사용한 글꼴과 라이브러리의 고지는 앱과 함께 설치되는 `THIRD_PARTY_NOTICES.txt`에 있습니다.
