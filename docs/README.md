# 문서 안내

[한국어](../README.md) · [English](../README.en.md) · [日本語](../README.ja.md) · [빌드와 검사](../BUILDING.md#checks) · [기여 방법](../CONTRIBUTING.md) · [보안 제보](../SECURITY.md)

## 개발 빌드

왼쪽 [도구 막대의 열 수와 순서](manual/ko/README.md#도구-순서-바꾸기)를 바꾸고 [키보드로 도구를 선택](manual/ko/shortcuts.md#도구-막대와-키보드)할 수 있습니다. [검증 기록](rust/evidence.md#172-도구-막대의-열-전환과-순서-변경-2026-12-21) · [다음 버전 변경 사항 초안](../release-notes/3.11.3.en.md)

## 3.11.2

[설치 파일](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.11.2) · [사용 설명서](https://github.com/nyabi-gh/Ugurugu/blob/v3.11.2/docs/manual/ko/README.md) · [단축키](https://github.com/nyabi-gh/Ugurugu/blob/v3.11.2/docs/manual/ko/shortcuts.md) · [변경 사항](../release-notes/3.11.2.en.md) · [출시 확인](rust/evidence-log.md#3112-출시-확인)

**3.9.2에서도 편집하려면 원본을 따로 보관하세요.** 레이어 마스크나 자유 변형 등 새 기능을 기록한 파일은 3.9.2에서 열리지 않습니다. [이전 버전 안내](#이전-버전)

[다른 캔버스에 붙여넣기](manual/ko/README.md#다른-캔버스에-붙여넣기) · [레이어 이동과 키프레임](manual/ko/README.md#레이어-이동) · [그라데이션 편집](manual/ko/README.md#그라데이션과-필터) · [편집 회귀 검사와 PSD 성능 측정](rust/evidence.md#171-편집과-미리보기-회귀-검사-2026-12-17)

## 사용 설명서

[우글거릴 대상 고르기](manual/ko/README.md#우글거릴-대상-고르기) · [정적 이미지 움직이기](manual/ko/README.md#정적-이미지-움직이기)

[레이어 버튼 두 줄 배치](manual/ko/README.md#레이어-상단-버튼)

[사용 설명서](manual/ko/README.md) · [단축키 대조](manual/ko/shortcuts.md) · [작업 공간 검증 기록](rust/evidence-log.md#3100-이후-작업-공간-검증)

[설정과 도움말](manual/ko/README.md#설정과-도움말) · [패널 옮기기](manual/ko/README.md#패널-옮기기) · [도구 순서와 아이콘](manual/ko/README.md#도구-순서-바꾸기) · [레이어 속성 아이콘](manual/ko/README.md#레이어-속성-아이콘)

| 찾는 내용 | 바로 가기 |
| --- | --- |
| 처음 만들기 | [움직이는 꽃](manual/ko/README.md#움직이는-꽃) · [튀는 공](manual/ko/README.md#튀는-공) · [눈 깜빡이기](manual/ko/README.md#눈-깜빡이기) |
| 그리기와 변형 | [도구](manual/ko/README.md#그리기) · [선택 영역과 자유 변형](manual/ko/README.md#일부만-골라-변형하기) · [선화 안쪽 채우기](manual/ko/README.md#선화-아래에-색-넣기) · [그라데이션 적용 위치와 재편집](manual/ko/README.md#그라데이션과-필터) |
| 보조 패널 | [작업 내역에서 단계 이동](manual/ko/README.md#작업-내역) · [서브 뷰에서 색 뽑기](manual/ko/README.md#서브-뷰) |
| 레이어 패널 | [버튼 그림](manual/ko/README.md#레이어-상단-버튼) · [레이어 고르기](manual/ko/README.md#레이어를-고르는-방법) · [마스크](manual/ko/README.md#레이어-마스크) · [결합](manual/ko/README.md#레이어-결합) |
| 단축키가 달라졌을 때 | [기본과 기존 배열 비교](manual/ko/README.md#단축키) · [정지 그림과 키프레임 이동](manual/ko/README.md#레이어-이동) · [문제 해결](manual/ko/README.md#문제-해결) |
| 파일을 열고 다른 앱으로 보내기 | [저장과 복구](manual/ko/README.md#저장과-복구) · [정지 그림과 애니메이션 출력](manual/ko/README.md#내보내기) · [PSD 호환 범위](manual/ko/README.md#psd로-주고받기) |

## 3.x 문서 (`rust/`)

| 문서 | 내용 |
| --- | --- |
| [제품 범위](rust/scope.md) | 구현한 기능, 지원 플랫폼, 실제 장치에서 더 확인할 항목 |
| [설계 결정](rust/decisions.md) | 동작을 정한 이유와 2.2.13에서 바뀐 점. 코드 주석의 옛 ID는 출처 칸에서 찾는다. |
| [편집 연산과 파일 형식](rust/adr-operations-and-format.md) | [레이어 마스크](rust/adr-operations-and-format.md#레이어-마스크), [병합과 결합](rust/adr-operations-and-format.md#3-병합과-결합), [필수 기능과 버전 호환성](rust/adr-operations-and-format.md#8-키프레임애니메이션-폴더와-필수-기능) |
| [2.x 파일 가져오기](rust/ugu-import.md) | `.ugu` 스키마 13 변환, 거절 조건, 시험 파일 |
| [측정 근거](rust/evidence.md) | [3.11.0 코드 검토 수정 및 검증](rust/evidence.md#168-3110-코드-검토-수정-및-검증-2026-12-16) · [그라데이션 레이어](rust/evidence.md#167-그라데이션-레이어-2026-12-16) · [대칭 블렌드 미리보기](rust/evidence.md#166-대칭-블렌드-미리보기-2026-12-15) · [레이어·마스크·PSD·서브 뷰·입력·접근성 검증](rust/evidence.md#165-레이어-편집과-파일-교환-2026-12-14) · [통과 그룹·선택 변형·기존 프로젝트 비교](rust/evidence.md#164-통과-그룹-클리핑과-선택-변형-2026-12-14) · [선택 경계·레이어 편집·PSD 저장 비교](rust/evidence.md#163-선택-경계와-레이어-편집psd-저장-2026-12-14) |
| [지난 검증 기록](rust/evidence-log.md) | [도구 순서·패널 이동·레이어 속성 회귀 시험 실행](../BUILDING.md#tool-order-panel-dragging-and-layer-controls) · [레이어와 파일 교환 회귀 시험 실행](../BUILDING.md#layer-editing-and-file-exchange) |
| [남은 일](rust/backlog.md) | 알려진 한계, 미룬 결정, 플랫폼별 미검증 항목과 개선 후보 |

결정과 근거, 열린 일은 위 표의 해당 문서 한 곳에 기록하고 다른 곳에서는 연결한다. 일을 닫으면 `backlog.md`의 행과 다른 문서의 해당 ID도 함께 지운다. [문서 검사](../tools/check_docs.py)가 상대 링크, 제목으로 가는 링크, 근거 절 번호와 남은 일 ID를 확인한다.

## 이전 버전

- 3.11.1 · [사용 설명서](https://github.com/nyabi-gh/Ugurugu/blob/v3.11.1/docs/manual/ko/README.md) · [변경 사항](../release-notes/3.11.1.en.md) · [출시 확인](rust/evidence-log.md#3111-출시-확인)
- 3.11.0 · [사용 설명서](https://github.com/nyabi-gh/Ugurugu/blob/v3.11.0/docs/manual/ko/README.md) · [변경 사항](../release-notes/3.11.0.en.md) · [출시 확인](rust/evidence-log.md#3110-출시-확인)
- 3.10.2 · [사용 설명서](https://github.com/nyabi-gh/Ugurugu/blob/v3.10.2/docs/manual/ko/README.md) · [변경 사항](../release-notes/3.10.2.en.md) · [출시 확인](rust/evidence-log.md#3102-출시-확인)
- 3.10.1 · [사용 설명서](https://github.com/nyabi-gh/Ugurugu/blob/v3.10.1/docs/manual/ko/README.md) · [변경 사항](../release-notes/3.10.1.en.md) · [출시 확인](rust/evidence-log.md#3101-출시-확인)
- 3.10.0 · [사용 설명서](https://github.com/nyabi-gh/Ugurugu/blob/v3.10.0/docs/manual/ko/README.md) · [변경 사항](../release-notes/3.10.0.en.md) · [출시 확인](rust/evidence-log.md#3100-출시-확인) · [출시 전 검증](rust/evidence-log.md#392-이후-개발판-검증)
- 3.9.2 · [사용 설명서](https://github.com/nyabi-gh/Ugurugu/blob/v3.9.2/docs/manual/ko/README.md) · [변경 사항](../release-notes/3.9.2.en.md) · [출시 확인](rust/evidence-log.md#392-출시-확인)
- 3.8.4 · [사용자 안내 검토 기록](manual-review.md)

3.0.0(2026-10-13)부터 Windows판을, 3.6.3(2026-11-17)부터 macOS(Apple Silicon)와 Linux(x64)판도 함께 냈다.

2.2.13(C++)과 웹판은 유지보수가 끝났다. 2026-10-13에 저장소에서 지운 2.x 코드는 `v2.2.13` 태그에서 볼 수 있다. 문서의 C++ 경로는 따로 적지 않으면 그 태그 기준이다. `.ugu` 시험 자료 생성기(`tools/FixtureGenerator.cpp`)는 `051a15e^`에 있다.

## 지운 문서

계획 문서는 일이 끝나면 지운다. 결정은 decisions.md, 측정은 evidence.md와 evidence-log.md, 남은 일은 backlog.md로 옮겼다. 문서에 남은 "m6-plan 2절", "plan-cross-platform 3.3절" 같은 출처는 아래 커밋에서 읽는다(`git show c65ccf1:docs/rust/m6-plan.md`).

| 지운 날 | 문서 | 원문 |
|---|---|---|
| 2026-10-12 | 마일스톤 계획(`RUST_WINDOWS_PORT_PLAN.md`, `rust/m0-close.md`, `rust/m2-plan.md`~`m6-plan.md`), 옛 측정 기록(`rust/m0-evidence.md`), 2.x 상태 문서(`project-status.md`), 검토 보고서(`ANALYSIS_REPORT.md`, `analysis-3.0.md`, `RUST_3_REVIEW_2026-10-12.md`)와 그 원자료(`review-evidence-*`) | `c65ccf1` |
| 2026-10-13 | 문서 탭·UI 다듬기 계획(`rust/plan-document-tabs.md`) | `70c27f4` |
| 2026-10-14 | 3.2.0 애니메이션 계획(`rust/plan-animation.md`) | `d0506ba` |
| 2026-11-17 | macOS·Linux 지원 계획(`rust/plan-cross-platform.md`) | `ced89bd` |
| 2026-12-04 | 2026-12-01 종합 검토 처리 결과(`RUST_3_REVIEW_2026-12-01.md`) | `b7c99f9` |

## 그 밖

공통 작업 규칙은 [AGENTS.md](../AGENTS.md)에 있다. [CLAUDE.md](../CLAUDE.md)도 이 파일을 참조한다. 제3자 고지는 패키지를 만들 때 [생성 스크립트](../tools/third_party_notices.py)가 `THIRD_PARTY_NOTICES.txt`로 만든다.
