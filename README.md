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

**[3.10.2 정식판 사용 설명서](https://github.com/nyabi-gh/Ugurugu/blob/v3.10.2/docs/manual/ko/README.md)**

| 플랫폼 | 지원 환경 | 3.10.2 설치 파일 |
| --- | --- | --- |
| Windows | Windows 10 이상, x64 | [Windows 설치 파일](https://github.com/nyabi-gh/Ugurugu/releases/download/v3.10.2/Ugurugu-3.10.2-Windows-x64-Setup.exe) |
| macOS | macOS 14 이상, Apple Silicon | [macOS 디스크 이미지](https://github.com/nyabi-gh/Ugurugu/releases/download/v3.10.2/Ugurugu-3.10.2-macOS-arm64.dmg) |
| Linux | x86_64, glibc 2.35 이상, X11 또는 Wayland, Vulkan 드라이버 | [Linux AppImage](https://github.com/nyabi-gh/Ugurugu/releases/download/v3.10.2/Ugurugu-3.10.2-Linux-x64.AppImage) |

macOS에서는 DMG를 열고 `Ugurugu 3.app`을 응용 프로그램 폴더로 옮기세요. Linux에서는 다운로드한 폴더에서 `chmod +x Ugurugu-3.10.2-Linux-x64.AppImage`를 실행한 뒤 파일을 여세요.

## 처음 시작하기

1. 브러시를 골라 선을 그립니다.
2. **우글거림** 패널에서 움직임을 고르고 재생 버튼을 누릅니다.
3. **파일 → 저장**으로 편집할 `.ugurugu` 원본을 남깁니다.
4. **파일** 메뉴에서 GIF나 WebP로 내보냅니다.

**F1**을 누르면 도움말에서 기능과 단축키를 검색할 수 있습니다.

[움직이는 꽃 따라 그리기](docs/manual/ko/README.md#움직이는-꽃) · [문서 모음](docs/README.md)

시작할 때 저장하지 않은 작업이 발견되면 **복구**를 선택하고 내용을 확인한 뒤 저장하세요.

## 3.10.2로 업데이트하기

기존 사용자는 **도움말 → 업데이트 확인…**을 선택하세요. 설치 버전은 [설정 → 정보](docs/manual/ko/README.md#설정과-도움말)에서 확인할 수 있습니다. 3.10.0에서 저장한 프로젝트는 그대로 열 수 있습니다.

- **3.9.2에서도 편집할 원본은 따로 보관하세요.** [레이어 마스크](docs/manual/ko/README.md#레이어-마스크)나 [자유 변형](docs/manual/ko/README.md#일부만-골라-변형하기)을 사용한 파일은 3.9.2에서 열리지 않습니다.
- 기본 단축키는 **P** 펜, **B** 브러시, **J** 색 혼합입니다. 그리기 도구에서 **Ctrl+드래그**로 그림을 옮기고 **Ctrl+Shift+클릭**으로 [레이어를 선택](docs/manual/ko/README.md#레이어를-고르는-방법)합니다. Mac에서는 Ctrl 대신 ⌘를 쓰세요.
- 다른 앱과 레이어를 주고받으려면 [PSD로 내보내세요](docs/manual/ko/README.md#psd로-주고받기). PSD에는 현재 프레임이 담기므로 애니메이션은 `.ugurugu`로 저장하세요.

## 3.10.2에서 달라진 점

- 도구 설정 맨 위에서 브러시를 먼저 고르세요. 목록이 접혀 있으면 현재 프리셋 이름을 누르세요.
- 글자 도구에서 [TTF·OTF 파일](docs/manual/ko/README.md)을 열면 설치 없이 현재 창에서 쓸 수 있습니다.
- 색 혼합과 선택 펜·지우개를 끄는 동안 브러시 원이 계속 보입니다. 자유 변형은 바뀐 영역만 갱신합니다.
- 톤 커브를 클릭하면 제어점이 추가됩니다. F1 도움말에서 메뉴 이름을 검색하면 해당 단축키가 모두 표시됩니다.

[전체 변경 사항(영어)](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.10.2)

## 개발판 레이어 패널

레이어 목록 아래 첫 줄에는 추가·병합·삭제 같은 명령이, 둘째 줄에는 클리핑·참조·잠금 같은 속성이 있습니다. 참조 레이어는 기존 등대 아이콘을 유지합니다.

[버튼 배치 보기](docs/manual/layer-bar.png) · [개발판 변경 사항(영어)](release-notes/3.10.3.en.md)

[문제 신고](https://github.com/nyabi-gh/Ugurugu/issues) · [보안 문제 제보](SECURITY.md)

## 크레딧과 라이선스

- App icon artwork by seuppi

Copyright (C) 2026 Nyabi (nyabi-gh). [GPL-3.0-or-later](LICENSE)로 배포합니다.
소스 빌드는 [BUILDING.md](BUILDING.md), 기여 방법은 [CONTRIBUTING.md](CONTRIBUTING.md)를 보세요.
사용한 글꼴과 라이브러리의 고지는 앱과 함께 설치되는 `THIRD_PARTY_NOTICES.txt`에 있습니다.
