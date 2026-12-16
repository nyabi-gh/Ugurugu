<p align="center">
  <img src="resources/icons/Ugurugu.png" width="112" alt="Ugurugu 앱 아이콘">
</p>

<h1 align="center">Ugurugu</h1>

<p align="center">
  선을 그리면 그림이 우글우글 움직여요. GIF나 WebP로 저장해 공유해 보세요.
</p>

<p align="center">
  <a href="https://github.com/nyabi-gh/Ugurugu/releases/latest"><img src="https://img.shields.io/github/v/release/nyabi-gh/Ugurugu?style=flat-square&color=ffc94a" alt="Latest release"></a>
  <a href="https://github.com/nyabi-gh/Ugurugu/releases"><img src="https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2Fnyabi-gh%2FUgurugu%2Fdownload-badge%2Fdownloads.json&style=flat-square" alt="Downloads"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-ffc94a?style=flat-square" alt="License"></a>
</p>

<p align="center"><b>KR</b> · <a href="README.en.md">EN</a> · <a href="README.ja.md">JP</a></p>

<p align="center">
  <strong><a href="docs/manual/ko/README.md">사용 설명서</a></strong> ·
  <a href="docs/manual/ko/shortcuts.md">단축키</a> ·
  <a href="#다운로드">다운로드</a>
</p>

<p align="center">
  <img src="docs/images/nyabi.gif" width="640" alt="우글거림 효과로 움직이는 손그림 예시">
</p>

## 다운로드

| 플랫폼 | 지원 환경 | 3.11.0 설치 파일 |
| --- | --- | --- |
| Windows | Windows 10 이상, x64 | [Windows 설치 파일](https://github.com/nyabi-gh/Ugurugu/releases/download/v3.11.0/Ugurugu-3.11.0-Windows-x64-Setup.exe) |
| macOS | macOS 14 이상, Apple Silicon | [macOS 디스크 이미지](https://github.com/nyabi-gh/Ugurugu/releases/download/v3.11.0/Ugurugu-3.11.0-macOS-arm64.dmg) |
| Linux | x86_64, glibc 2.35 이상, X11 또는 Wayland, Vulkan 드라이버 | [Linux AppImage](https://github.com/nyabi-gh/Ugurugu/releases/download/v3.11.0/Ugurugu-3.11.0-Linux-x64.AppImage) |

macOS에서는 DMG를 열고 `Ugurugu 3.app`을 응용 프로그램 폴더로 옮기세요. Linux에서는 다운로드한 폴더에서 `chmod +x Ugurugu-3.11.0-Linux-x64.AppImage`를 실행한 뒤 파일을 여세요.

## 처음 시작하기

1. 브러시를 골라 선을 그립니다.
2. **우글거림** 패널에서 움직임을 고르고 재생 버튼을 누릅니다.
3. **파일 → 저장**으로 편집할 `.ugurugu` 원본을 남깁니다.
4. **파일** 메뉴에서 GIF나 WebP로 내보냅니다.

**F1**을 누르면 도움말에서 기능과 단축키를 검색할 수 있습니다.

[움직이는 꽃 따라 그리기](docs/manual/ko/README.md#움직이는-꽃) · [문서 모음](docs/README.md)

시작할 때 저장하지 않은 작업이 발견되면 **복구**를 선택하고 내용을 확인한 뒤 저장하세요.

## 3.11.0으로 업데이트하기

기존 사용자는 **도움말 → 업데이트 확인…**을 선택하세요. 설치 버전은 [설정 → 정보](docs/manual/ko/README.md#설정과-도움말)에서 확인할 수 있습니다. 3.10.3에서 저장한 프로젝트는 그대로 열 수 있습니다.

- **3.9.2에서도 편집할 원본은 따로 보관하세요.** [레이어 마스크](docs/manual/ko/README.md#레이어-마스크)나 [자유 변형](docs/manual/ko/README.md#일부만-골라-변형하기)을 사용한 파일은 3.9.2에서 열리지 않습니다.
- 기본 단축키는 **P** 펜, **B** 브러시, **J** 색 혼합입니다. 그리기 도구에서 **Ctrl+드래그**로 그림을 옮기고 **Ctrl+Shift+클릭**으로 [레이어를 선택](docs/manual/ko/README.md#레이어를-고르는-방법)합니다. Mac에서는 Ctrl 대신 ⌘를 쓰세요.
- 다른 앱과 레이어를 주고받으려면 [PSD로 내보내세요](docs/manual/ko/README.md#psd로-주고받기). PSD에는 현재 프레임이 담기므로 애니메이션은 `.ugurugu`로 저장하세요.

## 3.11.0에서 달라진 점

- 정적 그림을 삽입하거나 붙여넣고 **우글거림 → 활성 레이어 → 이미지**를 고른 뒤 재생하세요. 손그림, 말랑말랑, 꿈틀꿈틀, 부들부들, 물결 중에서 고를 수 있습니다. **전체**를 선택하면 획과 이미지가 함께 움직입니다.
- GIF와 애니메이션 WebP에는 움직임이 담깁니다. PNG와 JPEG에는 우글거림이 적용되지 않습니다.
- **3.10.3 이하에서도 편집하려면 원본을 따로 보관하세요.** 이미지 우글거림을 저장한 프로젝트는 이전 버전에서 열 수 없습니다.

[정적 이미지 움직이기](docs/manual/ko/README.md#정적-이미지-움직이기) · [전체 변경 사항(영어)](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.11.0)

## 개발판 변경 사항

- **Shift+G**로 [그라데이션](docs/manual/ko/README.md#그라데이션과-필터)을 그리면 기본적으로 선 아래에 새 레이어가 생깁니다. 색이나 방향을 다시 바꾸려면 그라데이션 하나만 있는 레이어를 선택하고 **적용 위치 → 그라데이션 전용 레이어**를 고르세요.
- **우글거릴 대상**에서 **그린 선**, **삽입 이미지**, **둘 다** 중 하나를 고르세요. 버튼에 마우스를 올리면 무엇이 움직이는지 표시됩니다.

[문제 신고](https://github.com/nyabi-gh/Ugurugu/issues) · [보안 문제 제보](SECURITY.md)

## 크레딧과 라이선스

- App icon artwork by seuppi

Copyright (C) 2026 Nyabi (nyabi-gh). [GPL-3.0-or-later](LICENSE)로 배포합니다.
소스 빌드는 [BUILDING.md](BUILDING.md), 기여 방법은 [CONTRIBUTING.md](CONTRIBUTING.md)를 보세요.
사용한 글꼴과 라이브러리의 고지는 앱과 함께 설치되는 `THIRD_PARTY_NOTICES.txt`에 있습니다.
