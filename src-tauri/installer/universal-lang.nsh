; Microsoft ME7 Lab Hydrator: the two-chip setup's few messages in English, Korean and
; Japanese. With no pages, NSIS picks the language of Windows itself.
LoadLanguageFile "${NSISDIR}\Contrib\Language files\English.nlf"
LoadLanguageFile "${NSISDIR}\Contrib\Language files\Korean.nlf"
LoadLanguageFile "${NSISDIR}\Contrib\Language files\Japanese.nlf"

LangString me7uStarting ${LANG_ENGLISH} "Starting Microsoft ME7 Lab Hydrator setup..."
LangString me7uStarting ${LANG_KOREAN} "Microsoft ME7 Lab Hydrator 설치 프로그램을 시작하는 중..."
LangString me7uStarting ${LANG_JAPANESE} "Microsoft ME7 Lab Hydrator のセットアップを開始しています..."

LangString me7uAlready ${LANG_ENGLISH} "Microsoft ME7 Lab Hydrator setup is already starting. Wait for its window: it can take up to a minute while Windows Security checks it."
LangString me7uAlready ${LANG_KOREAN} "Microsoft ME7 Lab Hydrator 설치 프로그램이 이미 시작되고 있습니다. 창이 나타날 때까지 기다리세요. Windows 보안이 검사하는 동안 최대 1분 정도 걸릴 수 있습니다."
LangString me7uAlready ${LANG_JAPANESE} "Microsoft ME7 Lab Hydrator のセットアップは既に起動中です。ウィンドウが表示されるまでお待ちください。Windows セキュリティによる確認のため、最大 1 分ほどかかることがあります。"

LangString me7uNot64 ${LANG_ENGLISH} "Microsoft ME7 Lab Hydrator needs 64-bit Windows on an Intel, AMD or ARM processor."
LangString me7uNot64 ${LANG_KOREAN} "Microsoft ME7 Lab Hydrator에는 Intel, AMD 또는 ARM 프로세서의 64비트 Windows가 필요합니다."
LangString me7uNot64 ${LANG_JAPANESE} "Microsoft ME7 Lab Hydrator には、Intel、AMD、または ARM プロセッサで動作する 64 ビット版 Windows が必要です。"

LangString me7uNoStart ${LANG_ENGLISH} "The setup for this processor could not start. Your antivirus may have stopped it.$\r$\n$\r$\nDownload the setup for your processor instead from the release page: ME7-Lab-Hydrator-windows-x64-setup.exe (Intel or AMD) or ME7-Lab-Hydrator-windows-arm64-setup.exe (ARM).$\r$\n$\r$\nNot sure which? Settings > System > About > System type says $\"x64-based processor$\" (choose x64) or $\"ARM-based processor$\" (choose arm64)."
LangString me7uNoStart ${LANG_KOREAN} "이 프로세서용 설치 프로그램을 시작하지 못했습니다. 바이러스 백신이 막았을 수 있습니다.$\r$\n$\r$\n대신 릴리스 페이지에서 프로세서에 맞는 설치 프로그램을 다운로드하세요: ME7-Lab-Hydrator-windows-x64-setup.exe(Intel 또는 AMD) 또는 ME7-Lab-Hydrator-windows-arm64-setup.exe(ARM).$\r$\n$\r$\n어느 쪽인지 모르겠으면 설정(Settings) > 시스템(System) > 정보(About) > 시스템 종류(System type)를 보세요. $\"x64 기반 프로세서$\"이면 x64를, $\"ARM 기반 프로세서$\"이면 arm64를 선택하세요."
LangString me7uNoStart ${LANG_JAPANESE} "このプロセッサ用のセットアップを開始できませんでした。ウイルス対策ソフトが止めた可能性があります。$\r$\n$\r$\n代わりにリリース ページから、お使いのプロセッサ用のセットアップをダウンロードしてください: ME7-Lab-Hydrator-windows-x64-setup.exe (Intel または AMD) または ME7-Lab-Hydrator-windows-arm64-setup.exe (ARM)。$\r$\n$\r$\nどちらかわからない場合は、設定 (Settings) > システム (System) > バージョン情報 (About) > システムの種類 (System type) を確認してください。$\"x64 ベース プロセッサ$\" なら x64、$\"ARM ベース プロセッサ$\" なら arm64 を選びます。"
