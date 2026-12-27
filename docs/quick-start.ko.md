# Microsoft ME7 Lab Hydrator 빠른 시작

개요인 [README](../README.md), 전체 사용 안내서인 [Run a lab](guide.md)와 그 밖의 가이드는 영어로 제공됩니다.

이 페이지에서는 준비할 것, 앱 설치, 첫 랩 구축을 설명합니다.

## 준비할 것

- **본인이 전역 관리자인 Microsoft Diamond 테넌트 또는 CDX 테넌트.** 앱이 테넌트 전체 설정을 변경하므로 프로덕션 테넌트는 절대 사용하지 마세요.
- **같은 테넌트에 있고 본인이 소유자인 Azure 구독.** 랩의 데스크톱, 로그, AI 리소스가 이 구독에서 실행되며, 랩이 켜져 있는 동안 월 약 US$83가 듭니다. 새 랩은 DVWA, WebGoat, 새 위협 문서를 뺀 모든 랩 옵션이 켜진 상태로 시작하며, 그대로 두면 월 약 US$480입니다. 앱은 무엇이든 만들기 전에 비용을 먼저 보여 줍니다.
- **그 테넌트에 남아 있는 Microsoft 365 E7 라이선스.** 앱은 라이선스를 랩 사용자에게 할당할 뿐 라이선스를 구매하지 않습니다. 데모 테넌트는 라이선스 대부분을 샘플 사용자에게 할당해 두는 경우가 많습니다. 이때 앱은 본인이 확인한 샘플 사용자에게서 라이선스를 빌릴 수 있으며, 정리하면 다시 돌려줍니다.

## Windows에 설치

이 앱은 Windows 10 또는 11(S 모드 제외)이나 Apple silicon Mac에서 사용할 수 있습니다. 더 자세한 도움말은 영어 설치 안내의 [Windows 첫 실행](install-for-colleagues.md#first-run-on-windows)과 [Mac](install-for-colleagues.md#on-a-mac) 부분을 참고하세요.

1. [ME7-Lab-Hydrator-windows-setup.exe](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/ME7-Lab-Hydrator-windows-setup.exe)를 다운로드합니다. 설치 프로그램 하나로 Intel, AMD, ARM PC를 모두 지원합니다. 이 링크는 항상 최신 버전을 내려받습니다.
2. 설치 프로그램에 코드 서명이 없어서 Edge와 Windows가 각각 한 번씩 경고합니다. 정상이며, 그림의 순서대로 네 번만 선택하면 됩니다.

   ![Windows 경고를 넘기는 네 단계: Edge 다운로드 목록에서 점 세 개를 누르고 유지 선택, 삭제 옆의 화살표를 열고 그래도 계속 선택, Windows의 PC 보호 창에서 추가 정보 선택, 실행 선택](img/windows-first-run.ko.png)

   1. Edge의 다운로드 목록에서 파일 위에 마우스를 올리고 **…**(추가 작업, More actions)을 선택한 다음 **유지**(Keep)를 선택합니다. 목록을 닫았다면 Ctrl+J를 누르세요.
   2. **삭제**(Delete) 옆의 화살표를 열고 **그래도 계속**(Keep anyway)을 선택합니다.
   3. 설치 프로그램을 엽니다. **Windows의 PC 보호**(Windows protected your PC) 창이 나타나면 **추가 정보**(More info)를 선택합니다.
   4. 앱 이름이 **ME7-Lab-Hydrator-windows-setup.exe**인지 확인한 다음 **실행**(Run anyway)을 선택합니다.

   화면이 그림과 다르면 다음을 확인하세요. 경고는 Edge와 Windows의 표시 언어로 나타납니다.

   | 이렇게 보이면 | 이렇게 하세요 |
   | --- | --- |
   | **Windows의 PC 보호** 창에 **실행 안 함**(Don't run) 단추만 있음 | 본문의 **추가 정보**(More info) 링크를 먼저 선택하면 **실행**(Run anyway)이 나타납니다 |
   | Chrome을 쓰는데 다운로드가 멈춤 | Ctrl+J를 누르고 파일에서 **의심스러운 파일 다운로드**(Download suspicious file)나 **확인되지 않은 파일 다운로드**(Download unverified file)를 선택합니다 |
   | 파일을 열어도 아무 일도 일어나지 않음 | 다운로드 폴더에서 파일을 마우스 오른쪽 단추로 클릭하고 **속성**(Properties)을 선택한 다음, **차단 해제**(Unblock)를 선택하고 **확인**을 누른 뒤 다시 엽니다 |
   | **그래도 계속**(Keep anyway)이나 **실행**(Run anyway)이 끝까지 나오지 않음 | 이 PC의 정책이 서명되지 않은 다운로드를 차단하고 있습니다. IT 부서에 설치 프로그램을 허용해 달라고 요청하거나 다른 컴퓨터를 사용하세요 |

3. 설치 프로그램의 첫 화면에서 언어를 고릅니다: English, 한국어, 日本語. 설치 프로그램과 앱 창 모두 여기서 고른 언어로 표시됩니다.
4. 설치 프로그램의 안내에 따라 진행합니다. 앱은 현재 사용자 계정에만 설치됩니다. 이어서 **PC 준비**(Getting your PC ready) 단계에서 앱에 필요한 구성 요소(없는 경우 WebView2)와 선택 사항인 추가 항목 두 가지(PowerShell 7과 PowerShell 모듈 두 개)를 설치합니다. Windows가 관리자 승인을 요청하는 것은 선택 사항인 PowerShell 7뿐이므로 거부해도 됩니다. 1분쯤 지나면 점검이 계속되는 동안에도 **다음**(Next)을 선택할 수 있습니다.
5. 시작 메뉴에서 **Microsoft ME7 Lab Hydrator**를 시작합니다. 그 후로는 앱이 스스로 업데이트됩니다.

## Mac(Apple silicon)에 설치

![Mac에 설치: 앱을 응용 프로그램으로 끌어다 놓고, 터미널에서 xattr 한 줄을 실행. 앱이 손상되었다는 창이 나오면 취소 선택](img/mac-first-run.ko.png)

1. [ME7-Lab-Hydrator-macos-apple-silicon.dmg](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/ME7-Lab-Hydrator-macos-apple-silicon.dmg)를 다운로드하여 열고, **Microsoft ME7 Lab Hydrator**를 **응용 프로그램**(Applications)으로 끌어다 놓습니다.
2. 앱이 Apple의 공증을 받지 않아서, 다운로드 표시를 제거할 때까지 macOS가 앱 실행을 차단합니다. **터미널**(Terminal)을 열고(응용 프로그램 > 유틸리티) 다음 명령을 한 번 실행합니다.

   ```
   xattr -cr "/Applications/Microsoft ME7 Lab Hydrator.app"
   ```

   앱을 홈 폴더의 Applications 폴더에 넣었다면 경로를 `~/Applications/"Microsoft ME7 Lab Hydrator.app"`으로 바꾸세요.

   제대로 실행되면 아무것도 출력되지 않습니다. 그런 다음 앱을 엽니다. 이 명령보다 먼저 앱을 열어서 "손상되었기 때문에 열 수 없습니다"라는 창이 나왔다면 **휴지통으로 이동**이 아니라 **취소**를 선택하고 이 명령을 실행하세요. 앱은 손상되지 않았습니다.

   .dmg 대신 터미널 명령 한 줄로 설치할 수도 있습니다(`xattr` 단계가 필요 없습니다).

   ```
   curl -fsSL https://raw.githubusercontent.com/patrick-shim/ME7-LAB-HYDRATOR/main/scripts/install-mac.sh | bash
   ```

3. 앱 창은 Mac의 언어를 따릅니다. 언어를 바꾸려면 왼쪽 메뉴의 **앱 설정**(App settings)에서 **언어**(Language)를 고르세요.

## 첫 랩 구축

1. **랩**(Labs, 왼쪽 메뉴 맨 위의 랩 목록에서 **랩 추가…**(Add your lab…)): 랩 테넌트의 도메인(예: `contoso-lab.onmicrosoft.com`)을 입력하고 **랩 추가**(Add lab)를 선택합니다. 회사 테넌트가 아니라 랩 테넌트를 사용하세요.
2. **연결**(Connect):
   1. 공용 컴퓨터나 업무용 컴퓨터에서는 먼저 **로그인 및 포털을 열 위치**(Open sign-ins and portals in)를 **Edge InPrivate 창**(Edge InPrivate window)으로 설정하세요. 그러면 매번 랩 계정으로 깨끗하게 로그인할 수 있습니다.
   2. **테넌트 설정**(Set up tenant)을 선택하고(테넌트마다 한 번) 랩 테넌트의 전역 관리자로 로그인합니다.
   3. **Microsoft로 로그인**(Sign in with Microsoft)을 선택한 다음 Azure 구독을 고릅니다.
3. **랩 옵션**(Lab options): 새 랩은 일부러 취약하게 만든 앱인 **DVWA**와 **WebGoat**, 그리고 Perception을 자동으로 시작하는 **새 위협 문서**를 뺀 모든 옵션이 켜진 상태로 시작합니다. 필요 없는 옵션은 끄고, 시간대와 월 예산 경고를 확인하세요. 도메인은 여기서 묻지 않습니다. 구축이 시작되면 **구축** 페이지의 **웹 앱을 내 도메인에 연결**에서 DNS를 직접 바꿀 수 있는 도메인을 입력하세요. 도메인이 필요 없는 단계는 그동안 계속 구축되고, 도메인이 없으면 **도메인 없이 진행**을 선택하면 됩니다. 그런 다음 **저장하고 계획 검토**(Save and review the plan)를 선택합니다.
4. **구축**(Hydrate): 이번 실행으로 무엇이 바뀌고 비용이 얼마인지 읽은 다음 **랩 구축**(Hydrate lab)과 **시작**(Start)을 선택합니다. 상태 표시줄에는 앱이 작업 중인지, Microsoft를 기다리는 중인지, 본인의 조치를 기다리는 중인지가 항상 표시됩니다.
   - **본인 차례**(Your turn)인 단계는 구축 페이지 맨 위에 한 번에 하나씩 나옵니다. 열어야 할 포털 페이지와 클릭할 곳이 차례대로 나와 있습니다. 변경을 마친 다음 **지금 점검**(Check now)을 선택하세요. Microsoft가 앱에서 확인할 방법을 제공하지 않는 단계에서는 **완료했습니다**(I've done it)를 선택합니다. Defender 포털 단계에서는 **대신 해 주세요**(Do it for me)를 선택하면 앱의 자체 창에서 변경을 수행합니다.
   - 단계가 실패하면 그 이유가 표시됩니다. 원인을 해결한 다음 **구축 계속**(Continue hydrating)을 선택하세요.
   - VM 구축이 가장 오래 걸리며, 자동으로 진행되는 구축 시간은 모두 합쳐 약 35분입니다. 모든 랩 옵션을 켜면 2시간 정도 여유를 두세요.
5. **개요**(Overview): 랩의 현재 상태와 바로 해 볼 수 있는 항목을 보여 줍니다. 카드를 선택하면 **랩 실습**(Try the lab)의 해당 페이지가 열립니다. 페이지마다 **1. 준비 상태**, **2. 해 보기**, **3. 결과 보기와 되돌리기**의 같은 순서로 되어 있습니다.
   - **VM과 사용자**(VM and users): VM을 시작하거나 중지하고(중지된 VM에는 컴퓨팅 비용이 들지 않습니다), 임시 액세스 패스를 받아 랩 페르소나로 로그인합니다.
   - **에이전트 대화**(Agent chat): 랩의 샘플 에이전트와 대화합니다.
   - **위협 신호**(Threat signals): 테스트 경고를 보내고 Defender에서 확인합니다.
   - **Defender 헌팅**(Defender hunting): 랩이 보낸 신호를 KQL 쿼리로 쫓으며 SOC 분석가의 일을 실습합니다.
   - **웹 앱 공격과 방어**(Web app attack and defense): Juice Shop을 WAF가 있을 때와 없을 때 테스트해 비교합니다.
   - **Active Directory**: 도메인의 약점과 ID 공격을 조사합니다.
   - **Perception 플레이북**(Perception playbooks): 실행할 플레이북과 플레이북마다 입력할 값을 보여 줍니다.
6. 랩 사용을 마쳤다면:
   - **비용 절약**(Save cost)은 요금이 발생하는 Azure 리소스만 삭제합니다. 다음에 구축하면 다시 만들어집니다.
   - **정리**(Dehydrate)는 앱이 기록한 모든 변경을 되돌리고, 테넌트 전체에 적용된 변경은 항목마다 어떻게 할지 묻고, 랩이 만든 것 중 비용이 발생하는 항목이 남아 있지 않은지 확인합니다.

## Perception 시나리오(선택)

Perception 데모나 학습에 쓸 신호와 대상을 앱이 준비해 줍니다.

1. 새 랩에는 **랩 옵션**(Lab options)의 **Perception 시나리오**(Perception scenarios)가 켜져 있어 구축할 때 함께 만들어집니다. 꺼 두었다면 켜고 저장한 다음 **구축**(Hydrate)에서 **구축 계속**(Continue hydrating)을 선택합니다. 앱은 일부러 잘못 구성한 작은 Azure 리소스(인터넷에 열린 SSH, 서버에 둔 취약한 라이브러리(파일만), 권한이 과한 관리 ID, 가짜 고객 데이터가 든 스토리지 계정과 키 자격 증명 모음)를 별도 리소스 그룹에 만들고, Defender CSPM과 Defender for Key Vault를 켠 다음 테스트 경고를 보냅니다. 구독의 Azure Policy가 허용하지 않는 설정은 만들지 않고 [Perception 플레이북] 페이지에 [여기서는 구성 안 됨]과 이유로 표시합니다. 비용은 시나리오 리소스에 월 약 US$39이고(구독에 작은 서버 크기가 열려 있지 않으면 다음으로 배포되는 크기를 써서 최대 월 약 US$129), 여기에 구독 전체의 Defender CSPM(서버, 스토리지 계정, 데이터베이스마다 월 약 US$5.11)과 Defender for Key Vault(키 자격 증명 모음마다 월 약 US$0.25)가 더해집니다. 앱은 만들기 전에 구독 기준 합계를 보여 줍니다.
2. 시나리오가 만들어지면 **구축**(Hydrate)의 해당 단계와 **Perception 플레이북**(Perception playbooks) 페이지에 **이 랩이 Perception에 주는 것** 트리가 나옵니다. 시나리오가 만든 리소스마다 일부러 잘못 구성한 항목(발견 가능, 수정됨, 여기서는 구성 안 됨)과 그 항목을 다루는 플레이북이 함께 보이고, **플레이북별**을 고르면 플레이북마다 실행하는 Perception 에이전트와 이 랩에서 다루는 대상이 보입니다. 에이전트는 Defender 포털처럼 팀 색(레드, 블루, 그린) 타일에 에이전트마다 다른 아이콘으로 표시됩니다. 아래에는 Perception 플레이북 13개가 준비된 것부터 나옵니다. 플레이북마다 입력할 값이 있으면 **복사**(Copy)로 복사하세요.
3. [Perception 플레이북] 페이지에서 플레이북의 **시작**(Start)을 선택합니다. 앱이 대상과 대략적인 비용을 보여 주고, 동의하면 시작합니다. Defender 포털에서 직접 시작하려면 **Perception > Playbooks**, 플레이북, **New session**을 차례로 선택하고 값을 넣은 다음 **Start session**을 선택합니다.
4. 앱은 신호를 보낼 때마다 본인 사서함으로 무해한 테스트 피싱 메일("Action needed: confirm your payroll details before Friday")도 보냅니다. Outlook에서 이 메일을 열고 **보고 > 피싱 보고**(Report > Report phishing)를 선택하면 10~30분 안에 Defender가 "Email reported by user as malware or phish" 경고를 만들고, **Triage alert** 플레이북에 이 경고를 쓸 수 있습니다. Defender의 기본 제공 경고 튜닝이 이 경고를 바로 닫을 수 있습니다(**Resolved**, 담당 **Suppression rule**). 그럴 때는 경고를 열고 **Manage alert**에서 상태를 **New**로 바꾼 뒤 플레이북을 실행하세요. 판정은 **False Positive**로 나오는 것이 정상입니다. 메일에 랩 메일이라고 적혀 있고 링크도 무해하기 때문이며, 에이전트의 근거에서 무엇을 확인했는지 볼 수 있습니다. **위협 신호**(Threat signals) 페이지의 **경고 확인**(Check the alerts)을 선택하면 마지막 신호 세트로 생긴 경고(엔드포인트 테스트, 샘플 경고, 신고한 피싱)를 포털에 가지 않고 확인할 수 있습니다. [위협 신호] 페이지에 메일 보내기 권한이 없다는 안내가 보이면, 안내대로 **연결**(Connect)에서 **이 테넌트 다시 설정**(Set up this tenant again)을 전역 관리자로 한 번 실행하세요(메일 보내기 권한 `Mail.Send`).
5. 데모 전에는 [위협 신호] 페이지의 **신호 다시 보내기**(Send the signals again)로 새 경고를 보내고, 누군가 리소스를 고쳤다면 **시나리오 초기화**(Reset the scenario)로 다시 잘못된 상태로 되돌리세요. **비용 절약**(Save cost)과 **정리**(Dehydrate)는 시나리오 리소스를 지우고 두 플랜을 원래대로 돌려놓습니다.

## Active Directory 및 Defender for Identity(선택)

클라우드 전용 테넌트에는 Defender for Identity가 지켜볼 도메인 컨트롤러가 없습니다. 이 옵션은 랩 전용의 작은 Active Directory 도메인을 Azure에 만들어 Defender for Identity가 지켜보게 하고, Perception의 ID 플레이북(**Close identity attack paths used in your environment** 등)이 다룰 대상을 준비합니다.

1. 새 랩에는 **랩 옵션**(Lab options)의 **Active Directory 및 Defender for Identity**가 켜져 있어 구축할 때 함께 만들어집니다. 꺼 두었다면 켜고 저장한 다음 **구축**(Hydrate)에서 **구축 계속**(Continue hydrating)을 선택합니다. 앱은 공용 주소가 없는 Windows Server 2025 서버 두 대(도메인 컨트롤러 `me7dc-<월일-시각>`, 구성원 서버 `me7ws-<월일-시각>`. 예: 랩 `261221-1930`이면 `me7dc-1221-1930`)를 별도 리소스 그룹 `rg-me7lab-<id>-identity`에 만들고, 도메인 `me7lab-<id>.internal`을 구성하고, 일부러 약점 4개(암호가 만료되지 않는 관리자, 아무도 쓰지 않는 관리자, 서비스 주체 이름이 있는 관리자 서비스 계정, 제약 없는 위임이 설정된 구성원 서버)를 만듭니다. 비용은 월 약 US$288이며, 구독에 작은 크기가 열려 있지 않거나 구독에 Defender for Servers Plan 2가 켜져 있으면 최대 월 약 US$337입니다. 앱은 만들기 전에 비용을 먼저 보여 줍니다.
2. Defender for Identity 센서는 도메인 컨트롤러의 Defender for Endpoint 안에서 실행됩니다. 앱이 센서를 활성화하고 실행될 때까지 기다리며, 테넌트에서 처음 활성화할 때는 최대 1시간이 걸릴 수 있습니다. 센서 권한이 없다는 안내가 보이면 **연결**(Connect)에서 **이 테넌트 다시 설정**(Set up this tenant again)을 전역 관리자로 한 번 실행하세요. Microsoft가 앱의 센서 활성화를 받아 주지 않는 테넌트에서는 단계가 Defender 포털 **Settings > Identities > Sensors**에서 이 랩의 도메인 컨트롤러에 **Activate**를 선택하라고 안내하고, 그 뒤 센서의 활동으로 실행을 확인합니다. 이전 랩의 도메인 컨트롤러가 목록에 남아 있을 수 있으니 이 랩의 것만 활성화하세요.
3. 센서가 실행되면 앱이 구성원 서버에서 랩 직원 계정으로 ID 신호(계정 열거, SAMR, LDAP 조회, 암호 스프레이, 미끼 계정 로그인 시도 등)를 보냅니다. Defender for Identity는 대부분의 경고를 도메인을 1~4주 학습한 뒤에 만듭니다. 바로 보려면 Defender 포털 **Settings > Identities > Adjust alert thresholds**에서 **Recommended test mode**를 켜고, 미끼 계정 `me7lab-honeytoken`을 **Entity tags**에서 honeytoken으로 지정하세요. [Active Directory] 페이지에 두 설정으로 가는 버튼이 있습니다.
4. 데모 전에는 [Active Directory] 페이지의 **신호 다시 보내기**(Send the signals again)로 새 신호를 보내고, 누군가 약점을 고쳤다면 **약점 다시 설정**(Set up the weak spots again)을 선택하세요. **비용 절약**(Save cost)과 **정리**(Dehydrate)는 두 서버가 든 리소스 그룹을 지웁니다. 도메인만 지우고 랩의 나머지는 그대로 두려면 **정리**(Dehydrate) 페이지의 **Active Directory 제거**(Remove Active Directory)를 선택하세요.

## 언어

- 앱 창은 영어, 한국어, 일본어로 표시됩니다. **앱 설정**(App settings)의 **언어와 테마**(Language and theme)에서 바꿀 수 있습니다.
- 명령줄, 로그, Microsoft의 오류 메시지는 영어로 유지됩니다. 페르소나 이름과 역할 이름도 영어로 표시됩니다.
- Microsoft 포털의 메뉴 이름은 본인의 언어로 표시될 수도 있고 영어로 표시될 수도 있습니다. 단계 안내에는 두 가지가 모두 나와 있습니다.

## 도움말

- **사전 점검**(Readiness) 페이지의 **이 컴퓨터 점검**(Check this computer)은 이 컴퓨터가 Microsoft에 연결할 수 있는지, 앱에 필요한 것이 갖춰져 있는지 점검합니다. 누락된 것은 **모두 해결**(Fix everything)을 선택하면 추가됩니다. Windows에서 PowerShell 7(선택 사항)은 해당 행의 **설치**(Install) 버튼으로 따로 추가합니다.
- **구축**(Hydrate) 페이지 아래쪽의 **진단 정보 저장**(Save diagnostics)을 선택하면 암호와 토큰을 제외한 zip 파일 하나가 저장됩니다. Windows에서는 바탕 화면에, Mac에서는 앱의 데이터 폴더 안 diagnostics 폴더(`~/Library/Application Support/ME7LabHydrator/diagnostics`)에 저장되며, 저장이 끝나면 창에 저장 위치가 표시됩니다. 질문할 때 이 파일을 함께 보내세요.
- 문제와 해결 방법: [support.md](support.md)(영어)
