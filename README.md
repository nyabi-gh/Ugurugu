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

## 업데이트

**도움말 → 업데이트 확인…** · [3.11.0 변경 사항](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.11.0)

[3.11.0 설명서](https://github.com/nyabi-gh/Ugurugu/blob/v3.11.0/docs/manual/ko/README.md) · [개발판 변경 사항](release-notes/3.11.1.en.md)

3.11.0 이후 개발판에서는 다른 크기의 캔버스로 붙여넣을 때 화면 밖에 놓일 고정 선택 영역이 통째로 들어가면 중앙에 배치합니다. 우글거림 애니메이션을 끄면 이동 도구로 그림을 옮겨도 키프레임이 생기지 않습니다.

[이미지 우글거림](docs/manual/ko/README.md#정적-이미지-움직이기)을 사용하면 3.10.3 이하에서, 레이어 마스크나 자유 변형을 사용하면 3.9.2에서 파일을 열 수 없습니다. 이전 버전에서도 편집하려면 원본을 따로 보관하세요.

[문제 신고](https://github.com/nyabi-gh/Ugurugu/issues) · [보안 문제 제보](SECURITY.md)

## 크레딧과 라이선스

- App icon artwork by seuppi

Copyright (C) 2026 Nyabi (nyabi-gh). [GPL-3.0-or-later](LICENSE)로 배포합니다.
소스 빌드는 [BUILDING.md](BUILDING.md), 기여 방법은 [CONTRIBUTING.md](CONTRIBUTING.md)를 보세요.
사용한 글꼴과 라이브러리의 고지는 앱과 함께 설치되는 `THIRD_PARTY_NOTICES.txt`에 있습니다.
