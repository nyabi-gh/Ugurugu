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

## 다운로드

[정식판 3.9.2](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.9.2) · [3.9.2 사용 설명서](https://github.com/nyabi-gh/Ugurugu/blob/v3.9.2/docs/manual/ko/README.md) · [최신 릴리스](https://github.com/nyabi-gh/Ugurugu/releases/latest)

| 플랫폼 | 지원 환경 | 3.9.2 설치 파일 |
| --- | --- | --- |
| Windows | Windows 10 이상, x64 | `Ugurugu-3.9.2-Windows-x64-Setup.exe` |
| macOS | macOS 14 이상, Apple Silicon | `Ugurugu-3.9.2-macOS-arm64.dmg` |
| Linux | x86_64, glibc 2.35 이상, X11 또는 Wayland, Vulkan 드라이버 | `Ugurugu-3.9.2-Linux-x64.AppImage` |

Windows에서는 설치 파일을 실행하세요. macOS에서는 DMG를 열고 `Ugurugu 3.app`을 응용 프로그램 폴더로 옮깁니다. Linux에서는 받은 폴더에서 `chmod +x Ugurugu-3.9.2-Linux-x64.AppImage`로 실행 권한을 주고 파일을 엽니다.

macOS·Linux에서 실제 펜 태블릿으로 시험한 범위는 제한적입니다. 세 플랫폼 모두 앱에서 업데이트를 확인할 수 있습니다.

## 처음 시작하기

1. 브러시를 골라 선을 그립니다.
2. **우글거림** 패널에서 움직임을 고르고 재생 버튼을 누릅니다.
3. **파일 → 저장**으로 편집할 `.ugurugu` 원본을 남깁니다.
4. **파일** 메뉴에서 GIF나 WebP로 내보냅니다.

도움말(F1)에서 본문과 현재 단축키를 검색할 수 있습니다. 2.1.0 이후에 저장한 `.ugu`도 열 수 있습니다. 더 오래된 파일은 [2.2.13](https://github.com/nyabi-gh/Ugurugu/releases/tag/v2.2.13)에서 다시 저장하세요.

**3.9.2에서는** 그리던 도구에서 Ctrl+클릭(macOS는 ⌘+클릭)으로 그림의 레이어를 찾습니다. **레이어 컬러**로 어두운 색과 밝은 색을 지정하면 원본 그림과 투명도를 유지한 채 색을 바꿀 수 있습니다. 이 효과를 켜고 저장한 파일은 3.9.1 이하에서 열 수 없습니다. [3.9.2 변경 사항](release-notes/3.9.2.en.md)

**선을 매끄럽게 그리려면** 브러시를 선택하고 F5로 도구 설정을 열어 **손떨림 보정**을 높여 보세요. 빠른 선에서 펜이 늦게 따라오면 **속도에 따라 조절**을 켜세요.

## 이런 걸 할 수 있어요

- **우글거림**으로 선이 흔들리는 느낌을 정하고 레이어마다 움직임을 켜거나 끕니다.
- **애니메이션 → 애니메이션 도구**에서 키로 그림을 옮기거나 돌리고, 애니메이션 폴더에 프레임마다 다른 그림을 넣습니다.
- **색과 질감**은 그라데이션, 그라데이션 맵, 스크린톤과 패턴으로 조절합니다. 픽셀 모드에서 그린 도트 그림은 정수 배율로 키워 내보낼 수 있습니다.
- **작업 환경**은 편집 → 설정(Ctrl+K)에서 바꿉니다. macOS는 앱 메뉴(⌘K)에서 엽니다. 비정상 종료 후 복구 자료가 발견되면 내용을 확인하고 직접 저장하세요.

## 개발판에서 달라지는 점

아래 내용은 [다음 버전 변경 사항](release-notes/3.10.0.en.md)입니다. 3.9.2 설치 파일에는 포함되지 않습니다.

<img src="docs/manual/layer-bar.png" width="420" alt="개발판 레이어 버튼. 왼쪽 더보기, 오른쪽 레이어 추가, 그룹, 아래와 병합, 마스크, 삭제 순서. 위는 어두운 테마, 아래는 밝은 테마.">

- **레이어 패널** 하단 오른쪽에는 추가, 그룹, 아래 레이어와 병합, 마스크, 삭제가 있습니다. 왼쪽 **⋯**에서 복제, 그룹 해제, 순서 변경, 필터 추가를 찾으세요. [마스크](docs/manual/ko/README.md#레이어-마스크) 버튼은 선택 영역이 있으면 그 안만, 없으면 전체를 보여 줍니다.
- **통과 그룹** 위에 클리핑한 그림은 그룹 안에 그린 부분에만 보입니다. 내보낼 때 참조 레이어만 있던 그룹은 빈 그룹으로 처리됩니다. [클리핑 사용법](docs/manual/ko/README.md#투명-픽셀-잠금과-클리핑)
- **레이어 결합**으로 현재 프레임의 색이 달라지면 원본을 대체하기 전에 알려 줍니다. 움직임을 남기고 지금 보이는 그림만 한 장으로 만들려면 **표시 레이어 복사본 결합**을 쓰세요. [병합과 결합의 차이](docs/manual/ko/README.md#레이어-결합)
- **그리기**에 색 혼합, 선의 시작과 끝을 가늘게 하는 테이퍼, 자유 변형과 선택 펜이 추가됩니다. [선택과 채우기](docs/manual/ko/README.md#선택과-채우기)
- [작업 내역](docs/manual/ko/README.md#작업-내역)에서 편집 단계를 오갈 수 있습니다. 편집하던 마스크가 사라지면 그림 편집으로 돌아갑니다. [서브 뷰](docs/manual/ko/README.md#서브-뷰)에서 새 참고 그림을 열지 못하면 기존 그림과 보기 설정이 유지됩니다.
- [PSD](docs/manual/ko/README.md#psd로-주고받기)로 현재 프레임의 레이어를 주고받습니다. 색 보정이나 흐림 필터를 적용한 경우 합성된 그림 아래에 편집용 레이어가 숨겨져 있습니다. 애니메이션과 필터 설정은 `.ugurugu`에 보관하고 [3.9.2용 원본](docs/manual/ko/README.md#저장과-복구)도 따로 남겨 두세요.

## 자주 쓰는 단축키 (기본 설정인 클립 스튜디오 페인트 방식)

| 동작 | 3.9.2 정식판 | 개발판 |
| --- | --- | --- |
| 펜과 브러시 | `P`와 `B` 모두 브러시 | `P` 펜 · `B` 브러시 · `J` 색 혼합 |
| 그리던 도구로 레이어 찾기 | `Ctrl`+클릭 | `Ctrl+Shift`+클릭 |
| 선택과 변형 | `M` 선택 · `Ctrl+T` 변형 | 같은 키에 `Ctrl+Shift+T` 자유 변형 추가 |
| 레이어 이동 | 애니메이션 도구를 켜고 `K`로 키프레임 편집 | `K`로 그림 이동 · 애니메이션 도구를 켜면 키프레임 편집 |
| 레이어 합치기 | `Ctrl+E` 아래 레이어와 병합 | `Ctrl+E` 아래 레이어와 병합 · `Ctrl+Shift+E` 표시 레이어 결합 |
| 화면과 그림 이동 | `Space`+드래그로 화면 이동 | `Ctrl`+드래그로 그림 이동 · `Space`+드래그로 화면 이동 |

두 버전 모두 `E`로 지우고 `I`로 색을 찍습니다. `Ctrl+Z`로 실행 취소하고 `Ctrl+Y`로 다시 실행합니다. macOS에서는 일반 명령의 Ctrl을 ⌘로 바꿔 누르세요.

재생 버튼으로 재생하거나 멈추세요. P로 재생하려면 **설정 → 단축키**에서 **Ugurugu** 방식을 고르세요. 직접 지정한 키가 우선합니다.

[개발판 사용 설명서](docs/manual/ko/README.md) · [움직이는 꽃](docs/manual/ko/README.md#움직이는-꽃) · [튀는 공](docs/manual/ko/README.md#튀는-공) · [투명 배경으로 내보내기](docs/manual/ko/README.md#내보내기)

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
