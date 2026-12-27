# Microsoft ME7 Lab Hydrator クイック スタート

概要 ([README](../README.md))、詳しい使い方 ([Run a lab](guide.md)) とその他のガイドは英語のみで提供されています。

このページでは、必要なもの、アプリのインストール、最初のラボの構築について説明します。

## 必要なもの

- **自分がグローバル管理者である Microsoft Diamond テナントまたは CDX テナント。** アプリはテナント全体の設定を変更するため、本番テナントは絶対に使用しないでください。
- **同じテナント内にあり、自分が所有者である Azure サブスクリプション。** ラボのデスクトップ、ログ、AI リソースはこのサブスクリプションで動作し、ラボが稼働している間は月額約 US$83 のコストがかかります。新しいラボは、DVWA、WebGoat、新しい脅威の記事を除くすべてのラボのオプションがオンの状態で始まり、そのままの場合は月額約 US$480 です。アプリは何かを作成する前に、必ずコストを表示します。
- **そのテナントで空いている Microsoft 365 E7 ライセンス。** アプリはラボのユーザーにライセンスを割り当てるだけで、ライセンスを購入することはありません。デモ テナントでは、ライセンスの大半がサンプル ユーザーに割り当てられていることがよくあります。その場合、アプリは確認済みのサンプル ユーザーからライセンスを借りることができ、**撤去 (Dehydrate)** で返却します。

## Windows へのインストール

このアプリは、Windows 10 または 11 (S モードを除く)、または Apple シリコンの Mac で使えます。さらに詳しい手順は、英語のインストール ガイドの「[Windows での初回起動](install-for-colleagues.md#first-run-on-windows)」と「[Mac](install-for-colleagues.md#on-a-mac)」をご覧ください。

1. [ME7-Lab-Hydrator-windows-setup.exe](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/ME7-Lab-Hydrator-windows-setup.exe) をダウンロードします。1 つのインストーラーで Intel、AMD、ARM の PC に対応しています。このリンクからは常に最新バージョンがダウンロードされます。
2. インストーラーにはコード署名がないため、Edge と Windows がそれぞれ 1 回ずつ警告を表示します。これは正常な動作で、図の順に 4 回選ぶだけで進めます。

   ![Windows の警告を進める 4 つの手順: Edge のダウンロード一覧で 3 つの点から保存を選ぶ、削除の横の矢印を開いて保持するを選ぶ、Windows によって PC が保護されましたの画面で詳細情報を選ぶ、実行を選ぶ](img/windows-first-run.ja.png)

   1. Edge のダウンロード一覧でファイルにマウス ポインターを合わせ、**…** (その他のアクション、More actions) を選んでから、**保存 (Keep)** を選びます。一覧を閉じたときは Ctrl+J を押します。
   2. **削除 (Delete)** の横にある矢印を開き、**保持する (Keep anyway)** を選びます。
   3. インストーラーを開きます。**Windows によって PC が保護されました (Windows protected your PC)** と表示されたら、**詳細情報 (More info)** を選びます。
   4. アプリが **ME7-Lab-Hydrator-windows-setup.exe** であることを確認してから、**実行 (Run anyway)** を選びます。

   画面が図と違うときは、次を確認してください。警告は Edge と Windows の表示言語で表示されます。

   | 画面の状態 | 対処 |
   | --- | --- |
   | **Windows によって PC が保護されました** の画面に **実行しない (Don't run)** しかない | 先に本文の **詳細情報 (More info)** を選ぶと、**実行 (Run anyway)** が表示されます |
   | Chrome を使っていて、ダウンロードが止まる | Ctrl+J を押し、ファイルで **不審なファイルをダウンロード (Download suspicious file)** または **未確認のファイルをダウンロード (Download unverified file)** を選びます |
   | ファイルを開いても何も起こらない | ダウンロード フォルダーでファイルを右クリックして **プロパティ (Properties)** を選び、**許可する (Unblock)** にチェックを入れて **OK** を選んでから、もう一度開きます |
   | **保持する (Keep anyway)** や **実行 (Run anyway)** が最後まで表示されない | この PC のポリシーによって、署名のないダウンロードがブロックされています。IT 部門にインストーラーの許可を依頼するか、別のコンピューターを使用してください |

3. インストーラーの最初の画面で言語 (English、한국어、日本語) を選びます。インストーラーとアプリのウィンドウは、選んだ言語で表示されます。
4. 画面に従ってインストーラーを進めます。アプリは自分のユーザー アカウントにのみインストールされます。続いて **PC の準備 (Getting your PC ready)** の画面で、アプリに必要なもの (WebView2。ない場合のみ) と、省略可能な追加機能 2 つ (PowerShell 7 と 2 つの PowerShell モジュール) が追加されます。Windows が管理者の承認を求めるのは PowerShell 7 の場合だけです。PowerShell 7 は省略可能なので、拒否してもかまいません。1 分ほどたつと、チェックが続いている間でも **次へ (Next)** を選べるようになります。
5. スタート メニューから **Microsoft ME7 Lab Hydrator** を起動します。以降は、アプリが自動的に更新されます。

## Mac (Apple シリコン) へのインストール

![Mac へのインストール: アプリをアプリケーションにドラッグし、ターミナルで xattr の 1 行を実行。アプリが壊れているという画面が出たらキャンセルを選ぶ](img/mac-first-run.ja.png)

1. [ME7-Lab-Hydrator-macos-apple-silicon.dmg](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/ME7-Lab-Hydrator-macos-apple-silicon.dmg) をダウンロードして開き、**Microsoft ME7 Lab Hydrator** を **アプリケーション (Applications)** にドラッグします。
2. このアプリは Apple の公証を受けていないため、ダウンロードの印を取り除くまで macOS がブロックします。**ターミナル (Terminal)** (アプリケーション > ユーティリティ) を開き、次の行を 1 回実行します。

   ```
   xattr -cr "/Applications/Microsoft ME7 Lab Hydrator.app"
   ```

   アプリをホーム フォルダーの Applications フォルダーに入れた場合は、パスを `~/Applications/"Microsoft ME7 Lab Hydrator.app"` にしてください。

   成功した場合は何も表示されません。その後、アプリを開きます。この行より先にアプリを開いて「壊れているため開けません」と表示されたときは、**ゴミ箱に入れる** ではなく **キャンセル** を選び、この行を実行してください。アプリは壊れていません。

   .dmg の代わりに、ターミナルで次の 1 行を実行してインストールすることもできます (`xattr` の手順は不要です)。

   ```
   curl -fsSL https://raw.githubusercontent.com/patrick-shim/ME7-LAB-HYDRATOR/main/scripts/install-mac.sh | bash
   ```

3. ウィンドウの言語は Mac の言語設定に従います。変更するには、左側のメニューの **アプリの設定 (App settings)** で **言語 (Language)** を選びます。

## 最初のラボ

1. **ラボ (Labs)** (左側のメニューの一番上にあるラボの一覧で **ラボを追加… (Add your lab…)** を選びます): ラボ テナントのドメイン (例: `contoso-lab.onmicrosoft.com`) を入力し、**ラボを追加 (Add lab)** を選びます。自社のテナントではなく、ラボ用のテナントを使用してください。
2. **接続 (Connect)**:
   1. 共有コンピューターや職場のコンピューターでは、まず **サインインとポータルを開く場所 (Open sign-ins and portals in)** を **Edge の InPrivate ウィンドウ (Edge InPrivate window)** に設定します。こうすると、毎回ラボのアカウントでまっさらな状態からサインインできます。
   2. **テナントをセットアップ (Set up tenant)** を選び (テナントごとに 1 回)、ラボ テナントのグローバル管理者としてサインインします。
   3. **Microsoft でサインイン (Sign in with Microsoft)** を選んでから、Azure サブスクリプションを選びます。
3. **ラボのオプション (Lab options)**: 新しいラボは、意図的に脆弱にしたアプリの **DVWA** と **WebGoat**、および Perception を自動で開始する **新しい脅威の記事** を除き、すべてのオプションがオンの状態で始まります。不要なオプションをオフにし、タイム ゾーンと月額の予算アラートを確認します。ドメインはここではたずねません。構築が始まったら、**構築** ページの **Web アプリを自分のドメインに接続** で、DNS を自分で変更できるドメインを入力します。ドメインが不要なステップはその間も構築され、ドメインがない場合は **ドメインなしで続ける** を選びます。最後に **保存してプランを確認 (Save and review the plan)** を選びます。
4. **構築 (Hydrate)**: 今回の実行で何が変更され、どれだけのコストがかかるかを確認してから、**ラボを構築 (Hydrate lab)**、**開始 (Start)** の順に選びます。ステータス バーには、アプリが処理中か、Microsoft を待っているか、あなたの操作を待っているかが常に表示されます。
   - **操作をお願いします (Your turn)** のステップは、構築ページの一番上に 1 つずつ表示されます。開くポータルのページと、クリックする箇所も順に表示されます。変更を行ってから **今すぐチェック (Check now)** を選びます。Microsoft がチェックの手段を用意していないステップでは、**完了しました (I've done it)** を選びます。Defender ポータルのステップでは、**代わりに実行 (Do it for me)** を選ぶと、アプリ自身のウィンドウで変更が行われます。
   - ステップが失敗した場合は、その理由が表示されます。原因を解決してから、**構築を続ける (Continue hydrating)** を選びます。
   - 最も時間がかかるのは VM です。操作不要の構築に、合計で約 35 分かかります。すべてのラボのオプションをオンにする場合は、2 時間ほど見込んでください。
5. **概要 (Overview)**: ラボの現在の状態と、すぐに試せる項目が表示されます。カードを選ぶと、**ラボの演習 (Try the lab)** の該当ページが開きます。どのページも **1. 準備状況**、**2. 試す**、**3. 結果の確認と元に戻す** の同じ順序になっています。
   - **VM とユーザー (VM and users)**: VM を起動、停止し (停止中の VM にはコンピューティングのコストがかかりません)、一時アクセス パスを取得してラボのペルソナとしてサインインします。
   - **エージェントとの会話 (Agent chat)**: ラボのサンプル エージェントと会話します。
   - **脅威シグナル (Threat signals)**: テスト アラートを送信し、Defender で確認します。
   - **Defender ハンティング (Defender hunting)**: ラボが送信したシグナルを KQL クエリで追い、SOC アナリストの仕事を練習します。
   - **Web アプリの攻撃と防御 (Web app attack and defense)**: Juice Shop を WAF ありとなしでテストして比較します。
   - **Active Directory**: ドメインの弱点と ID 攻撃を調査します。
   - **Perception プレイブック (Perception playbooks)**: 実行するプレイブックと、それぞれに入力する値が表示されます。
6. 使い終わったら:
   - **コスト節約 (Save cost)** は、課金対象の Azure リソースだけを削除します。次回の構築で再作成されます。
   - **撤去 (Dehydrate)** は、アプリが記録したすべての変更を元に戻し、テナント全体に及ぶ変更については 1 つずつ確認を求め、ラボが作成したものでコストが発生し続けているものがないことをチェックします。

## Perception シナリオ (オプション)

Perception のデモや学習に使うシグナルと対象を、アプリが用意します。

1. 新しいラボでは **ラボのオプション (Lab options)** の **Perception シナリオ (Perception scenarios)** がオンになっており、構築時に一緒に作成されます。オフにしていた場合は、オンにして保存し、**構築 (Hydrate)** で **構築を続ける (Continue hydrating)** を選択します。アプリは、意図的に誤って構成した小さな Azure リソース (インターネットに公開された SSH、サーバー上の脆弱なライブラリ (ファイルのみ)、過剰な権限を持つマネージド ID、架空の顧客データを保存したストレージ アカウントとキー コンテナー) を専用のリソース グループに作成し、Defender CSPM と Defender for Key Vault を有効にしてから、テスト アラートを送信します。サブスクリプションの Azure Policy が許可しない設定は作成せず、[Perception プレイブック] ページに [ここでは未構成] と理由を表示します。コストはシナリオのリソースで月額約 US$39 (サブスクリプションで小さいサーバー サイズが使えない場合は、作成できる次のサイズを使うため最大で月額約 US$129) で、これにサブスクリプション全体の Defender CSPM (サーバー、ストレージ アカウント、データベースごとに月額約 US$5.11) と Defender for Key Vault (キー コンテナーごとに月額約 US$0.25) が加わります。アプリは作成前に、サブスクリプションでの合計を表示します。
2. シナリオが作成されると、**構築 (Hydrate)** の該当ステップと **Perception プレイブック (Perception playbooks)** ページに、**このラボが Perception に提供するもの** のツリーが表示されます。シナリオが作成したリソースごとに、意図的に誤って構成した項目 (検出可能、修正済み、ここでは未構成) と、それを扱うプレイブックが表示されます。**プレイブック別** を選ぶと、プレイブックごとに実行される Perception エージェントと、このラボで扱う対象が表示されます。エージェントは Defender ポータルと同じように、チームの色 (レッド、ブルー、グリーン) のタイルにエージェントごとのアイコンで表示されます。その下に、Perception の 13 個のプレイブックが準備完了のものから順に表示されます。入力する値がある場合は **コピー (Copy)** でコピーしてください。
3. [Perception プレイブック] ページで、プレイブックの **開始 (Start)** を選択します。アプリが対象とおおよその費用を表示し、同意すると開始します。Defender ポータルで直接開始するには、**Perception > Playbooks**、プレイブック、**New session** の順に選択し、値を入力して **Start session** を選択します。
4. シグナルを送信するたびに、アプリはご自身のメールボックスに無害なテスト用フィッシング メール ("Action needed: confirm your payroll details before Friday") も送信します。Outlook でこのメールを開いて **報告 > フィッシングの報告 (Report > Report phishing)** を選択すると、10 ～ 30 分以内に Defender がアラート "Email reported by user as malware or phish" を作成し、**Triage alert** プレイブックで使えます。Defender の組み込みのアラート チューニングが、このアラートをすぐに閉じることがあります (**Resolved**、割り当て先 **Suppression rule**)。その場合は、アラートを開いて **Manage alert** で状態を **New** に戻してから、プレイブックを実行してください。判定は **False Positive** になるのが正常です。メールにラボのメッセージであることが書かれていて、リンクも無害だからです。エージェントの根拠で、何を確認して判断したかを確認できます。**脅威シグナル (Threat signals)** ページの **アラートを確認 (Check the alerts)** を選ぶと、前回のシグナルのセットで発生したアラート (エンドポイントのテスト、サンプル アラート、報告したフィッシング メール) をポータルに移動せずに確認できます。[脅威シグナル] ページにメール送信の権限がないという案内が表示されたら、案内どおり、**接続 (Connect)** で **このテナントを再セットアップ (Set up this tenant again)** をグローバル管理者として 1 回実行してください (メール送信の権限 `Mail.Send`)。
5. デモの前には [脅威シグナル] ページの **シグナルを再送信 (Send the signals again)** で新しいアラートを送信し、誰かがリソースを修正した場合は **シナリオをリセット (Reset the scenario)** で誤った状態に戻してください。**コスト節約 (Save cost)** と **撤去 (Dehydrate)** は、シナリオのリソースを削除し、2 つのプランを元に戻します。

## Active Directory と Defender for Identity (オプション)

クラウドのみのテナントには、Defender for Identity が監視するドメイン コントローラーがありません。このオプションは、ラボ専用の小さな Active Directory ドメインを Azure に作成して Defender for Identity に監視させ、Perception の ID プレイブック (**Close identity attack paths used in your environment** など) が扱う対象を用意します。

1. 新しいラボでは **ラボのオプション (Lab options)** の **Active Directory と Defender for Identity** がオンになっており、構築時に一緒に作成されます。オフにしていた場合は、オンにして保存し、**構築 (Hydrate)** で **構築を続ける (Continue hydrating)** を選択します。アプリは、パブリック アドレスのない Windows Server 2025 サーバー 2 台 (ドメイン コントローラー `me7dc-<月日-時刻>`、メンバー サーバー `me7ws-<月日-時刻>`。例: ラボ `261221-1930` なら `me7dc-1221-1930`) を専用のリソース グループ `rg-me7lab-<id>-identity` に作成し、ドメイン `me7lab-<id>.internal` を構成して、意図的な弱点を 4 つ (パスワードが無期限の管理者、誰も使わない管理者、サービス プリンシパル名を持つ管理者のサービス アカウント、制約のない委任が設定されたメンバー サーバー) 設定します。コストは月約 US$288 で、サブスクリプションに小さいサイズが空いていない場合やサブスクリプションで Defender for Servers Plan 2 がオンの場合は最大で月約 US$337 です。アプリは作成前にコストを表示します。
2. Defender for Identity のセンサーは、ドメイン コントローラーの Defender for Endpoint の中で動作します。アプリがセンサーを有効化し、動作するまで待ちます。テナントで初めて有効化するときは最大 1 時間かかることがあります。センサーの権限がないという案内が表示された場合は、**接続 (Connect)** で **このテナントを再セットアップ (Set up this tenant again)** をグローバル管理者として一度実行してください。Microsoft がアプリによるセンサーの有効化を受け付けないテナントでは、ステップが Defender ポータルの **Settings > Identities > Sensors** でこのラボのドメイン コントローラーの **Activate** を選ぶよう案内し、その後センサーのアクティビティで動作を確認します。以前のラボのドメイン コントローラーが一覧に残っている場合があるので、このラボのものだけを有効化してください。
3. センサーが動作すると、アプリはメンバー サーバーからラボの従業員アカウントで ID シグナル (アカウント列挙、SAMR、LDAP 検索、パスワード スプレー、おとりアカウントでのサインイン試行など) を送信します。Defender for Identity はほとんどのアラートを、ドメインを 1~4 週間学習した後に生成します。すぐに確認するには、Defender ポータルの **Settings > Identities > Adjust alert thresholds** で **Recommended test mode** をオンにし、おとりアカウント `me7lab-honeytoken` を **Entity tags** で honeytoken に指定してください。[Active Directory] ページに、2 つの設定を開くボタンがあります。
4. デモの前には [Active Directory] ページの **シグナルを再送信 (Send the signals again)** で新しいシグナルを送信し、誰かが弱点を修正した場合は **弱点を再設定 (Set up the weak spots again)** を選択してください。**コスト節約 (Save cost)** と **撤去 (Dehydrate)** は、2 台のサーバーを含むリソース グループを削除します。ドメインだけを削除してラボの残りはそのままにするには、**撤去 (Dehydrate)** ページの **Active Directory を削除 (Remove Active Directory)** を選択してください。

## 言語

- ウィンドウは英語、韓国語、日本語で表示できます。**アプリの設定 (App settings)** の **言語とテーマ (Language and theme)** で変更します。
- コマンド ライン、ログ、Microsoft のエラー メッセージは英語のままです。ペルソナ名 (Lab AI Admin など) も英語のままです。Microsoft のロール名は、多くが Microsoft のポータルと同じ日本語名で表示されます。
- Microsoft のポータルでは、メニュー名が自分の言語で表示される場合と、英語で表示される場合があります。ステップには両方が記載されています。

## ヘルプ

- **事前チェック (Readiness)** ページの **このコンピューターを確認 (Check this computer)** は、このコンピューターが Microsoft に接続できるかどうかと、アプリに必要なものがそろっているかどうかをチェックします。**すべて修正 (Fix everything)** を選ぶと、不足しているものが追加されます。Windows では、PowerShell 7 (省略可能) はその行の **インストール (Install)** ボタンで個別に追加します。
- **構築 (Hydrate)** ページの下部にある **診断情報を保存 (Save diagnostics)** を選ぶと、パスワードとトークンを取り除いた zip ファイルが 1 つ保存されます。保存先は、Windows ではデスクトップ、Mac ではアプリのデータ フォルダー内の diagnostics フォルダー (`~/Library/Application Support/ME7LabHydrator/diagnostics`) です。保存が終わると、ウィンドウに保存先が表示されます。質問するときに、このファイルを添えて送ってください。
- 問題と解決方法: [support.md](support.md) (英語)
