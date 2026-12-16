; *** Inno Setup version 6.5.0+ Hindi messages ***
;
; Written for DegenView (packaging/windows/degenview.iss) from Inno Setup's own message
; list; Inno Setup ships no Hindi file.
;
; To download user-contributed translations of this file, go to:
;   https://jrsoftware.org/files/istrans/
;
; Note: When translating this text, do not add periods (.) to the end of
; messages that didn't have them already, because on those messages Inno
; Setup adds the periods automatically (appending a period would result in
; two periods being displayed).

[LangOptions]
; The following three entries are very important. Be sure to read and
; understand the '[LangOptions] section' topic in the help file.
LanguageName=हिन्दी
LanguageID=$0439
; LanguageCodePage should always be set if possible, even if this file is Unicode
; Hindi has no ANSI code page, so it is 0
LanguageCodePage=0
; If the language you are translating to requires special font faces or
; sizes, uncomment any of the following entries and change them accordingly.
;DialogFontName=
;DialogFontSize=9
;DialogFontBaseScaleWidth=7
;DialogFontBaseScaleHeight=15
;WelcomeFontName=Segoe UI
;WelcomeFontSize=14

[Messages]

; *** Application titles
SetupAppTitle=सेटअप
SetupWindowTitle=सेटअप - %1
UninstallAppTitle=अनइंस्टॉल
UninstallAppFullTitle=%1 अनइंस्टॉल

; *** Misc. common
InformationTitle=जानकारी
ConfirmTitle=पुष्टि करें
ErrorTitle=त्रुटि

; *** SetupLdr messages
SetupLdrStartupMessage=इससे %1 इंस्टॉल होगा। क्या आप जारी रखना चाहते हैं?
LdrCannotCreateTemp=अस्थायी फ़ाइल नहीं बनाई जा सकी। सेटअप रोक दिया गया
LdrCannotExecTemp=अस्थायी फ़ोल्डर में फ़ाइल नहीं चलाई जा सकी। सेटअप रोक दिया गया
HelpTextNote=

; *** Startup error messages
LastErrorMessage=%1।%n%nत्रुटि %2: %3
SetupFileMissing=इंस्टॉलेशन फ़ोल्डर में फ़ाइल %1 मौजूद नहीं है। कृपया समस्या ठीक करें या प्रोग्राम की नई कॉपी प्राप्त करें।
SetupFileCorrupt=सेटअप फ़ाइलें करप्ट हैं। कृपया प्रोग्राम की नई कॉपी प्राप्त करें।
SetupFileCorruptOrWrongVer=सेटअप फ़ाइलें करप्ट हैं या सेटअप के इस वर्शन के साथ संगत नहीं हैं। कृपया समस्या ठीक करें या प्रोग्राम की नई कॉपी प्राप्त करें।
InvalidParameter=कमांड लाइन पर एक अमान्य पैरामीटर दिया गया:%n%n%1
SetupAlreadyRunning=सेटअप पहले से चल रहा है।
WindowsVersionNotSupported=यह प्रोग्राम आपके कंप्यूटर पर चल रहे Windows के वर्शन का समर्थन नहीं करता।
WindowsServicePackRequired=इस प्रोग्राम के लिए %1 Service Pack %2 या इसके बाद का वर्शन आवश्यक है।
NotOnThisPlatform=यह प्रोग्राम %1 पर नहीं चलेगा।
OnlyOnThisPlatform=इस प्रोग्राम को %1 पर ही चलाया जाना चाहिए।
OnlyOnTheseArchitectures=यह प्रोग्राम केवल Windows के उन वर्शन पर इंस्टॉल किया जा सकता है जो इन प्रोसेसर आर्किटेक्चर के लिए बने हैं:%n%n%1
WinVersionTooLowError=इस प्रोग्राम के लिए %1 वर्शन %2 या इसके बाद का वर्शन आवश्यक है।
WinVersionTooHighError=यह प्रोग्राम %1 वर्शन %2 या इसके बाद के वर्शन पर इंस्टॉल नहीं किया जा सकता।
AdminPrivilegesRequired=इस प्रोग्राम को इंस्टॉल करते समय आपको व्यवस्थापक के रूप में साइन इन होना चाहिए।
PowerUserPrivilegesRequired=इस प्रोग्राम को इंस्टॉल करते समय आपको व्यवस्थापक या Power Users समूह के सदस्य के रूप में साइन इन होना चाहिए।
SetupAppRunningError=सेटअप ने पाया है कि %1 अभी चल रहा है।%n%nकृपया अभी इसके सभी इंस्टेंस बंद करें, फिर जारी रखने के लिए “ठीक” या बाहर निकलने के लिए “रद्द करें” पर क्लिक करें।
UninstallAppRunningError=अनइंस्टॉल प्रोग्राम ने पाया है कि %1 अभी चल रहा है।%n%nकृपया अभी इसके सभी इंस्टेंस बंद करें, फिर जारी रखने के लिए “ठीक” या बाहर निकलने के लिए “रद्द करें” पर क्लिक करें।

; *** Startup questions
PrivilegesRequiredOverrideTitle=सेटअप इंस्टॉल मोड चुनें
PrivilegesRequiredOverrideInstruction=इंस्टॉल मोड चुनें
PrivilegesRequiredOverrideText1=%1 को सभी उपयोगकर्ताओं के लिए (व्यवस्थापक अनुमतियाँ आवश्यक) या केवल आपके लिए इंस्टॉल किया जा सकता है।
PrivilegesRequiredOverrideText2=%1 को केवल आपके लिए या सभी उपयोगकर्ताओं के लिए (व्यवस्थापक अनुमतियाँ आवश्यक) इंस्टॉल किया जा सकता है।
PrivilegesRequiredOverrideAllUsers=सभी उपयोगकर्ताओं के लिए इंस्टॉल करें(&A)
PrivilegesRequiredOverrideAllUsersRecommended=सभी उपयोगकर्ताओं के लिए इंस्टॉल करें(&A) (अनुशंसित)
PrivilegesRequiredOverrideCurrentUser=केवल मेरे लिए इंस्टॉल करें(&M)
PrivilegesRequiredOverrideCurrentUserRecommended=केवल मेरे लिए इंस्टॉल करें(&M) (अनुशंसित)

; *** Misc. errors
ErrorCreatingDir=सेटअप फ़ोल्डर “%1” नहीं बना सका
ErrorTooManyFilesInDir=फ़ोल्डर “%1” में फ़ाइल नहीं बनाई जा सकी, क्योंकि उसमें बहुत अधिक फ़ाइलें हैं

; *** Setup common messages
ExitSetupTitle=सेटअप से बाहर निकलें
ExitSetupMessage=सेटअप पूरा नहीं हुआ है। यदि आप अभी बाहर निकलते हैं, तो प्रोग्राम इंस्टॉल नहीं होगा।%n%nइंस्टॉलेशन पूरा करने के लिए आप बाद में सेटअप फिर से चला सकते हैं।%n%nसेटअप से बाहर निकलें?
AboutSetupMenuItem=सेटअप के बारे में(&A)...
AboutSetupTitle=सेटअप के बारे में
AboutSetupMessage=%1 वर्शन %2%n%3%n%n%1 होम पेज:%n%4
AboutSetupNote=
TranslatorNote=

; *** Buttons
ButtonBack=< पीछे(&B)
ButtonNext=अगला(&N) >
ButtonInstall=इंस्टॉल करें(&I)
ButtonOK=ठीक
ButtonCancel=रद्द करें
ButtonYes=हाँ(&Y)
ButtonYesToAll=सभी के लिए हाँ(&A)
ButtonNo=नहीं(&N)
ButtonNoToAll=सभी के लिए नहीं(&O)
ButtonFinish=समाप्त करें(&F)
ButtonBrowse=ब्राउज़ करें(&B)...
ButtonWizardBrowse=ब्राउज़ करें(&R)...
ButtonNewFolder=नया फ़ोल्डर बनाएँ(&M)

; *** "Select Language" dialog messages
SelectLanguageTitle=सेटअप की भाषा चुनें
SelectLanguageLabel=इंस्टॉलेशन के दौरान उपयोग की जाने वाली भाषा चुनें।

; *** Common wizard text
ClickNext=जारी रखने के लिए “अगला” पर या सेटअप से बाहर निकलने के लिए “रद्द करें” पर क्लिक करें।
BeveledLabel=
BrowseDialogTitle=फ़ोल्डर के लिए ब्राउज़ करें
BrowseDialogLabel=नीचे दी गई सूची में से कोई फ़ोल्डर चुनें, फिर “ठीक” पर क्लिक करें।
NewFolderName=नया फ़ोल्डर

; *** "Welcome" wizard page
WelcomeLabel1=[name] सेटअप विज़ार्ड में आपका स्वागत है
WelcomeLabel2=इससे आपके कंप्यूटर पर [name/ver] इंस्टॉल होगा।%n%nयह अनुशंसा की जाती है कि जारी रखने से पहले आप अन्य सभी ऐप्लिकेशन बंद कर दें।

; *** "Password" wizard page
WizardPassword=पासवर्ड
PasswordLabel1=यह इंस्टॉलेशन पासवर्ड से सुरक्षित है।
PasswordLabel3=कृपया पासवर्ड दर्ज करें, फिर जारी रखने के लिए “अगला” पर क्लिक करें। पासवर्ड केस-सेंसिटिव होते हैं।
PasswordEditLabel=पासवर्ड(&P):
IncorrectPassword=आपके द्वारा दर्ज किया गया पासवर्ड सही नहीं है। कृपया पुनः प्रयास करें।

; *** "License Agreement" wizard page
WizardLicense=लाइसेंस अनुबंध
LicenseLabel=कृपया जारी रखने से पहले निम्न महत्वपूर्ण जानकारी पढ़ें।
LicenseLabel3=कृपया निम्न लाइसेंस अनुबंध पढ़ें। इंस्टॉलेशन जारी रखने से पहले आपको इस अनुबंध की शर्तें स्वीकार करनी होंगी।
LicenseAccepted=मुझे अनुबंध स्वीकार है(&A)
LicenseNotAccepted=मुझे अनुबंध स्वीकार नहीं है(&D)

; *** "Information" wizard pages
WizardInfoBefore=जानकारी
InfoBeforeLabel=कृपया जारी रखने से पहले निम्न महत्वपूर्ण जानकारी पढ़ें।
InfoBeforeClickLabel=जब आप सेटअप जारी रखने के लिए तैयार हों, तो “अगला” पर क्लिक करें।
WizardInfoAfter=जानकारी
InfoAfterLabel=कृपया जारी रखने से पहले निम्न महत्वपूर्ण जानकारी पढ़ें।
InfoAfterClickLabel=जब आप सेटअप जारी रखने के लिए तैयार हों, तो “अगला” पर क्लिक करें।

; *** "User Information" wizard page
WizardUserInfo=उपयोगकर्ता जानकारी
UserInfoDesc=कृपया अपनी जानकारी दर्ज करें।
UserInfoName=उपयोगकर्ता का नाम(&U):
UserInfoOrg=संगठन(&O):
UserInfoSerial=सीरियल नंबर(&S):
UserInfoNameRequired=आपको नाम दर्ज करना होगा।

; *** "Select Destination Location" wizard page
WizardSelectDir=इंस्टॉल करने का स्थान चुनें
SelectDirDesc=[name] को कहाँ इंस्टॉल किया जाना चाहिए?
SelectDirLabel3=सेटअप [name] को निम्न फ़ोल्डर में इंस्टॉल करेगा।
SelectDirBrowseLabel=जारी रखने के लिए “अगला” पर क्लिक करें। यदि आप कोई दूसरा फ़ोल्डर चुनना चाहते हैं, तो “ब्राउज़ करें” पर क्लिक करें।
DiskSpaceGBLabel=कम से कम [gb] GB खाली डिस्क स्थान आवश्यक है।
DiskSpaceMBLabel=कम से कम [mb] MB खाली डिस्क स्थान आवश्यक है।
CannotInstallToNetworkDrive=सेटअप नेटवर्क ड्राइव पर इंस्टॉल नहीं कर सकता।
CannotInstallToUNCPath=सेटअप UNC पथ पर इंस्टॉल नहीं कर सकता।
InvalidPath=आपको ड्राइव अक्षर के साथ पूरा पथ दर्ज करना होगा; उदाहरण के लिए:%n%nC:\APP%n%nया इस रूप में UNC पथ:%n%n\\server\share
InvalidDrive=आपके द्वारा चुनी गई ड्राइव या UNC शेयर मौजूद नहीं है या एक्सेस करने योग्य नहीं है। कृपया कोई दूसरा चुनें।
DiskSpaceWarningTitle=डिस्क स्थान पर्याप्त नहीं है
DiskSpaceWarning=सेटअप को इंस्टॉल करने के लिए कम से कम %1 KB खाली स्थान चाहिए, लेकिन चुनी गई ड्राइव में केवल %2 KB उपलब्ध है।%n%nक्या आप फिर भी जारी रखना चाहते हैं?
DirNameTooLong=फ़ोल्डर का नाम या पथ बहुत लंबा है।
InvalidDirName=फ़ोल्डर का नाम मान्य नहीं है।
BadDirName32=फ़ोल्डर के नाम में निम्न में से कोई भी वर्ण नहीं हो सकता:%n%n%1
DirExistsTitle=फ़ोल्डर मौजूद है
DirExists=फ़ोल्डर:%n%n%1%n%nपहले से मौजूद है। क्या आप फिर भी उस फ़ोल्डर में इंस्टॉल करना चाहते हैं?
DirDoesntExistTitle=फ़ोल्डर मौजूद नहीं है
DirDoesntExist=फ़ोल्डर:%n%n%1%n%nमौजूद नहीं है। क्या आप यह फ़ोल्डर बनाना चाहते हैं?

; *** "Select Components" wizard page
WizardSelectComponents=घटक चुनें
SelectComponentsDesc=कौन से घटक इंस्टॉल किए जाने चाहिए?
SelectComponentsLabel2=जिन घटकों को आप इंस्टॉल करना चाहते हैं उन्हें चुनें; जिन्हें इंस्टॉल नहीं करना चाहते उन्हें अनचेक करें। जारी रखने के लिए तैयार होने पर “अगला” पर क्लिक करें।
FullInstallation=पूर्ण इंस्टॉलेशन
; if possible don't translate 'Compact' as 'Minimal' (I mean 'Minimal' in your language)
CompactInstallation=कॉम्पैक्ट इंस्टॉलेशन
CustomInstallation=कस्टम इंस्टॉलेशन
NoUninstallWarningTitle=घटक मौजूद हैं
NoUninstallWarning=सेटअप ने पाया है कि निम्न घटक आपके कंप्यूटर पर पहले से इंस्टॉल हैं:%n%n%1%n%nइन घटकों का चयन हटाने से वे अनइंस्टॉल नहीं होंगे।%n%nक्या आप फिर भी जारी रखना चाहते हैं?
ComponentSize1=%1 KB
ComponentSize2=%1 MB
ComponentsDiskSpaceGBLabel=वर्तमान चयन के लिए कम से कम [gb] GB डिस्क स्थान आवश्यक है।
ComponentsDiskSpaceMBLabel=वर्तमान चयन के लिए कम से कम [mb] MB डिस्क स्थान आवश्यक है।

; *** "Select Additional Tasks" wizard page
WizardSelectTasks=अतिरिक्त कार्य चुनें
SelectTasksDesc=कौन से अतिरिक्त कार्य किए जाने चाहिए?
SelectTasksLabel2=[name] इंस्टॉल करते समय सेटअप से जो अतिरिक्त कार्य करवाना चाहते हैं उन्हें चुनें, फिर “अगला” पर क्लिक करें।

; *** "Select Start Menu Folder" wizard page
WizardSelectProgramGroup=प्रारंभ मेनू फ़ोल्डर चुनें
SelectStartMenuFolderDesc=सेटअप को प्रोग्राम के शॉर्टकट कहाँ रखने चाहिए?
SelectStartMenuFolderLabel3=सेटअप निम्न प्रारंभ मेनू फ़ोल्डर में प्रोग्राम के शॉर्टकट बनाएगा।
SelectStartMenuFolderBrowseLabel=जारी रखने के लिए “अगला” पर क्लिक करें। यदि आप कोई दूसरा फ़ोल्डर चुनना चाहते हैं, तो “ब्राउज़ करें” पर क्लिक करें।
MustEnterGroupName=आपको फ़ोल्डर का नाम दर्ज करना होगा।
GroupNameTooLong=फ़ोल्डर का नाम या पथ बहुत लंबा है।
InvalidGroupName=फ़ोल्डर का नाम मान्य नहीं है।
BadGroupName=फ़ोल्डर के नाम में निम्न में से कोई भी वर्ण नहीं हो सकता:%n%n%1
NoProgramGroupCheck2=प्रारंभ मेनू फ़ोल्डर न बनाएँ(&D)

; *** "Ready to Install" wizard page
WizardReady=इंस्टॉल करने के लिए तैयार
ReadyLabel1=सेटअप अब आपके कंप्यूटर पर [name] इंस्टॉल करना शुरू करने के लिए तैयार है।
ReadyLabel2a=इंस्टॉलेशन जारी रखने के लिए “इंस्टॉल करें” पर क्लिक करें, या किसी सेटिंग को देखने या बदलने के लिए “पीछे” पर क्लिक करें।
ReadyLabel2b=इंस्टॉलेशन जारी रखने के लिए “इंस्टॉल करें” पर क्लिक करें।
ReadyMemoUserInfo=उपयोगकर्ता जानकारी:
ReadyMemoDir=इंस्टॉल करने का स्थान:
ReadyMemoType=सेटअप का प्रकार:
ReadyMemoComponents=चुने गए घटक:
ReadyMemoGroup=प्रारंभ मेनू फ़ोल्डर:
ReadyMemoTasks=अतिरिक्त कार्य:

; *** TDownloadWizardPage wizard page and DownloadTemporaryFile
DownloadingLabel2=फ़ाइलें डाउनलोड हो रही हैं...
ButtonStopDownload=डाउनलोड रोकें(&S)
StopDownload=क्या आप वाकई डाउनलोड रोकना चाहते हैं?
ErrorDownloadAborted=डाउनलोड रोक दिया गया
ErrorDownloadFailed=डाउनलोड विफल: %1 %2
ErrorDownloadSizeFailed=साइज़ प्राप्त करना विफल: %1 %2
ErrorProgress=अमान्य प्रगति: %2 में से %1
ErrorFileSize=अमान्य फ़ाइल साइज़: अपेक्षित %1, मिला %2

; *** TExtractionWizardPage wizard page and ExtractArchive
ExtractingLabel=फ़ाइलें एक्सट्रैक्ट हो रही हैं...
ButtonStopExtraction=एक्सट्रैक्ट करना रोकें(&S)
StopExtraction=क्या आप वाकई एक्सट्रैक्ट करना रोकना चाहते हैं?
ErrorExtractionAborted=एक्सट्रैक्ट करना रोक दिया गया
ErrorExtractionFailed=एक्सट्रैक्ट करना विफल: %1

; *** Archive extraction failure details
ArchiveIncorrectPassword=पासवर्ड गलत है
ArchiveIsCorrupted=आर्काइव करप्ट है
ArchiveUnsupportedFormat=आर्काइव फ़ॉर्मेट समर्थित नहीं है

; *** "Preparing to Install" wizard page
WizardPreparing=इंस्टॉल करने की तैयारी हो रही है
PreparingDesc=सेटअप आपके कंप्यूटर पर [name] इंस्टॉल करने की तैयारी कर रहा है।
PreviousInstallNotCompleted=किसी पिछले प्रोग्राम का इंस्टॉलेशन या निष्कासन पूरा नहीं हुआ था। उसे पूरा करने के लिए आपको अपना कंप्यूटर पुनरारंभ करना होगा।%n%nकंप्यूटर पुनरारंभ करने के बाद, [name] का इंस्टॉलेशन पूरा करने के लिए सेटअप फिर से चलाएँ।
CannotContinue=सेटअप जारी नहीं रह सकता। कृपया बाहर निकलने के लिए “रद्द करें” पर क्लिक करें।
ApplicationsFound=निम्न ऐप्लिकेशन उन फ़ाइलों का उपयोग कर रहे हैं जिन्हें सेटअप को अपडेट करना है। यह अनुशंसा की जाती है कि आप सेटअप को इन ऐप्लिकेशन को स्वचालित रूप से बंद करने दें।
ApplicationsFound2=निम्न ऐप्लिकेशन उन फ़ाइलों का उपयोग कर रहे हैं जिन्हें सेटअप को अपडेट करना है। यह अनुशंसा की जाती है कि आप सेटअप को इन ऐप्लिकेशन को स्वचालित रूप से बंद करने दें। इंस्टॉलेशन पूरा होने के बाद, सेटअप इन ऐप्लिकेशन को पुनरारंभ करने का प्रयास करेगा।
CloseApplications=ऐप्लिकेशन स्वचालित रूप से बंद करें(&A)
DontCloseApplications=ऐप्लिकेशन बंद न करें(&D)
ErrorCloseApplications=सेटअप सभी ऐप्लिकेशन को स्वचालित रूप से बंद नहीं कर सका। यह अनुशंसा की जाती है कि जारी रखने से पहले आप उन सभी ऐप्लिकेशन को बंद कर दें जो सेटअप द्वारा अपडेट की जाने वाली फ़ाइलों का उपयोग कर रहे हैं।
PrepareToInstallNeedsRestart=सेटअप को आपका कंप्यूटर पुनरारंभ करना होगा। कंप्यूटर पुनरारंभ करने के बाद, [name] का इंस्टॉलेशन पूरा करने के लिए सेटअप फिर से चलाएँ।%n%nक्या आप अभी पुनरारंभ करना चाहते हैं?

; *** "Installing" wizard page
WizardInstalling=इंस्टॉल हो रहा है
InstallingLabel=कृपया प्रतीक्षा करें, सेटअप आपके कंप्यूटर पर [name] इंस्टॉल कर रहा है।

; *** "Setup Completed" wizard page
FinishedHeadingLabel=[name] सेटअप विज़ार्ड पूरा हो रहा है
FinishedLabelNoIcons=सेटअप ने आपके कंप्यूटर पर [name] इंस्टॉल कर दिया है।
FinishedLabel=सेटअप ने आपके कंप्यूटर पर [name] इंस्टॉल कर दिया है। आप इंस्टॉल किए गए शॉर्टकट से ऐप्लिकेशन लॉन्च कर सकते हैं।
ClickFinish=सेटअप से बाहर निकलने के लिए “समाप्त करें” पर क्लिक करें।
FinishedRestartLabel=[name] का इंस्टॉलेशन पूरा करने के लिए, सेटअप को आपका कंप्यूटर पुनरारंभ करना होगा। क्या आप अभी पुनरारंभ करना चाहते हैं?
FinishedRestartMessage=[name] का इंस्टॉलेशन पूरा करने के लिए, सेटअप को आपका कंप्यूटर पुनरारंभ करना होगा।%n%nक्या आप अभी पुनरारंभ करना चाहते हैं?
ShowReadmeCheck=हाँ, मैं README फ़ाइल देखना चाहता/चाहती हूँ
YesRadio=हाँ, कंप्यूटर अभी पुनरारंभ करें(&Y)
NoRadio=नहीं, मैं कंप्यूटर बाद में पुनरारंभ करूँगा/करूँगी(&N)
; used for example as 'Run MyProg.exe'
RunEntryExec=%1 चलाएँ
; used for example as 'View Readme.txt'
RunEntryShellExec=%1 देखें

; *** "Setup Needs the Next Disk" stuff
ChangeDiskTitle=सेटअप को अगली डिस्क चाहिए
SelectDiskLabel2=कृपया डिस्क %1 डालें और “ठीक” पर क्लिक करें।%n%nयदि इस डिस्क की फ़ाइलें नीचे दिखाए गए फ़ोल्डर के अलावा किसी अन्य फ़ोल्डर में मिल सकती हैं, तो सही पथ दर्ज करें या “ब्राउज़ करें” पर क्लिक करें।
PathLabel=पथ(&P):
FileNotInDir2=“%2” में फ़ाइल “%1” नहीं मिली। कृपया सही डिस्क डालें या कोई दूसरा फ़ोल्डर चुनें।
SelectDirectoryLabel=कृपया अगली डिस्क का स्थान बताएँ।

; *** Installation phase messages
SetupAborted=सेटअप पूरा नहीं हुआ।%n%nकृपया समस्या ठीक करें और सेटअप फिर से चलाएँ।
AbortRetryIgnoreSelectAction=कार्रवाई चुनें
AbortRetryIgnoreRetry=पुनः प्रयास करें(&T)
AbortRetryIgnoreIgnore=त्रुटि को अनदेखा करें और जारी रखें(&I)
AbortRetryIgnoreCancel=इंस्टॉलेशन रद्द करें
RetryCancelSelectAction=कार्रवाई चुनें
RetryCancelRetry=पुनः प्रयास करें(&T)
RetryCancelCancel=रद्द करें

; *** Installation status messages
StatusClosingApplications=ऐप्लिकेशन बंद किए जा रहे हैं...
StatusCreateDirs=फ़ोल्डर बनाए जा रहे हैं...
StatusExtractFiles=फ़ाइलें एक्सट्रैक्ट हो रही हैं...
StatusDownloadFiles=फ़ाइलें डाउनलोड हो रही हैं...
StatusCreateIcons=शॉर्टकट बनाए जा रहे हैं...
StatusCreateIniEntries=INI प्रविष्टियाँ बनाई जा रही हैं...
StatusCreateRegistryEntries=रजिस्ट्री प्रविष्टियाँ बनाई जा रही हैं...
StatusRegisterFiles=फ़ाइलें रजिस्टर की जा रही हैं...
StatusSavingUninstall=अनइंस्टॉल जानकारी सहेजी जा रही है...
StatusRunProgram=इंस्टॉलेशन पूरा किया जा रहा है...
StatusRestartingApplications=ऐप्लिकेशन पुनरारंभ किए जा रहे हैं...
StatusRollback=बदलाव वापस लिए जा रहे हैं...

; *** Misc. errors
ErrorInternal2=आंतरिक त्रुटि: %1
ErrorFunctionFailedNoCode=%1 विफल
ErrorFunctionFailed=%1 विफल; कोड %2
ErrorFunctionFailedWithMessage=%1 विफल; कोड %2।%n%3
ErrorExecutingProgram=फ़ाइल नहीं चलाई जा सकी:%n%1

; *** Registry errors
ErrorRegOpenKey=रजिस्ट्री कुंजी खोलने में त्रुटि:%n%1\%2
ErrorRegCreateKey=रजिस्ट्री कुंजी बनाने में त्रुटि:%n%1\%2
ErrorRegWriteKey=रजिस्ट्री कुंजी में लिखने में त्रुटि:%n%1\%2

; *** INI errors
ErrorIniEntry=फ़ाइल “%1” में INI प्रविष्टि बनाने में त्रुटि।

; *** File copying errors
FileAbortRetryIgnoreSkipNotRecommended=यह फ़ाइल छोड़ें(&S) (अनुशंसित नहीं)
FileAbortRetryIgnoreIgnoreNotRecommended=त्रुटि को अनदेखा करें और जारी रखें(&I) (अनुशंसित नहीं)
SourceIsCorrupted=स्रोत फ़ाइल करप्ट है
SourceDoesntExist=स्रोत फ़ाइल “%1” मौजूद नहीं है
SourceVerificationFailed=स्रोत फ़ाइल का सत्यापन विफल: %1
VerificationSignatureDoesntExist=हस्ताक्षर फ़ाइल “%1” मौजूद नहीं है
VerificationSignatureInvalid=हस्ताक्षर फ़ाइल “%1” अमान्य है
VerificationKeyNotFound=हस्ताक्षर फ़ाइल “%1” में एक अज्ञात कुंजी का उपयोग हुआ है
VerificationFileNameIncorrect=फ़ाइल का नाम गलत है
VerificationFileTagIncorrect=फ़ाइल का टैग गलत है
VerificationFileSizeIncorrect=फ़ाइल का साइज़ गलत है
VerificationFileHashIncorrect=फ़ाइल का हैश गलत है
ExistingFileReadOnly2=मौजूदा फ़ाइल को बदला नहीं जा सका क्योंकि वह केवल-पढ़ने के लिए चिह्नित है।
ExistingFileReadOnlyRetry=केवल-पढ़ने की विशेषता हटाएँ और पुनः प्रयास करें(&R)
ExistingFileReadOnlyKeepExisting=मौजूदा फ़ाइल रखें(&K)
ErrorReadingExistingDest=मौजूदा फ़ाइल को पढ़ने का प्रयास करते समय त्रुटि हुई:
FileExistsSelectAction=कार्रवाई चुनें
FileExists2=फ़ाइल पहले से मौजूद है।
FileExistsOverwriteExisting=मौजूदा फ़ाइल को अधिलेखित करें(&O)
FileExistsKeepExisting=मौजूदा फ़ाइल रखें(&K)
FileExistsOverwriteOrKeepAll=अगले विरोधों के लिए भी यही करें(&D)
ExistingFileNewerSelectAction=कार्रवाई चुनें
ExistingFileNewer2=मौजूदा फ़ाइल उस फ़ाइल से नई है जिसे सेटअप इंस्टॉल करने का प्रयास कर रहा है।
ExistingFileNewerOverwriteExisting=मौजूदा फ़ाइल को अधिलेखित करें(&O)
ExistingFileNewerKeepExisting=मौजूदा फ़ाइल रखें(&K) (अनुशंसित)
ExistingFileNewerOverwriteOrKeepAll=अगले विरोधों के लिए भी यही करें(&D)
ErrorChangingAttr=मौजूदा फ़ाइल की विशेषताएँ बदलने का प्रयास करते समय त्रुटि हुई:
ErrorCreatingTemp=गंतव्य फ़ोल्डर में फ़ाइल बनाने का प्रयास करते समय त्रुटि हुई:
ErrorReadingSource=स्रोत फ़ाइल को पढ़ने का प्रयास करते समय त्रुटि हुई:
ErrorCopying=फ़ाइल कॉपी करने का प्रयास करते समय त्रुटि हुई:
ErrorDownloading=फ़ाइल डाउनलोड करने का प्रयास करते समय त्रुटि हुई:
ErrorExtracting=आर्काइव एक्सट्रैक्ट करने का प्रयास करते समय त्रुटि हुई:
ErrorReplacingExistingFile=मौजूदा फ़ाइल को बदलने का प्रयास करते समय त्रुटि हुई:
ErrorRestartReplace=RestartReplace विफल:
ErrorRenamingTemp=गंतव्य फ़ोल्डर में किसी फ़ाइल का नाम बदलने का प्रयास करते समय त्रुटि हुई:
ErrorRegisterServer=DLL/OCX रजिस्टर नहीं किया जा सका: %1
ErrorRegSvr32Failed=RegSvr32 एग्ज़िट कोड %1 के साथ विफल हुआ
ErrorRegisterTypeLib=टाइप लाइब्रेरी रजिस्टर नहीं की जा सकी: %1

; *** Uninstall display name markings
; used for example as 'My Program (32-bit)'
UninstallDisplayNameMark=%1 (%2)
; used for example as 'My Program (32-bit, All users)'
UninstallDisplayNameMarks=%1 (%2, %3)
UninstallDisplayNameMark32Bit=32-बिट
UninstallDisplayNameMark64Bit=64-बिट
UninstallDisplayNameMarkAllUsers=सभी उपयोगकर्ता
UninstallDisplayNameMarkCurrentUser=वर्तमान उपयोगकर्ता

; *** Post-installation errors
ErrorOpeningReadme=README फ़ाइल खोलने का प्रयास करते समय त्रुटि हुई।
ErrorRestartingComputer=सेटअप कंप्यूटर को पुनरारंभ नहीं कर सका। कृपया इसे मैन्युअल रूप से करें।

; *** Uninstaller messages
UninstallNotFound=फ़ाइल “%1” मौजूद नहीं है। अनइंस्टॉल नहीं किया जा सकता।
UninstallOpenError=फ़ाइल “%1” नहीं खोली जा सकी। अनइंस्टॉल नहीं किया जा सकता
UninstallUnsupportedVer=अनइंस्टॉल लॉग फ़ाइल “%1” ऐसे फ़ॉर्मेट में है जिसे अनइंस्टॉलर का यह वर्शन नहीं पहचानता। अनइंस्टॉल नहीं किया जा सकता
UninstallUnknownEntry=अनइंस्टॉल लॉग में एक अज्ञात प्रविष्टि (%1) मिली
ConfirmUninstall=क्या आप वाकई %1 और इसके सभी घटकों को पूरी तरह हटाना चाहते हैं?
UninstallOnlyOnWin64=यह इंस्टॉलेशन केवल 64-बिट Windows पर अनइंस्टॉल किया जा सकता है।
OnlyAdminCanUninstall=यह इंस्टॉलेशन केवल व्यवस्थापक अनुमतियों वाला उपयोगकर्ता अनइंस्टॉल कर सकता है।
UninstallStatusLabel=कृपया प्रतीक्षा करें, %1 को आपके कंप्यूटर से हटाया जा रहा है।
UninstalledAll=%1 को आपके कंप्यूटर से सफलतापूर्वक हटा दिया गया।
UninstalledMost=%1 अनइंस्टॉल पूरा हुआ।%n%nकुछ आइटम हटाए नहीं जा सके। इन्हें मैन्युअल रूप से हटाया जा सकता है।
UninstalledAndNeedsRestart=%1 का अनइंस्टॉलेशन पूरा करने के लिए, आपका कंप्यूटर पुनरारंभ करना होगा।%n%nक्या आप अभी पुनरारंभ करना चाहते हैं?
UninstallDataCorrupted=फ़ाइल “%1” करप्ट है। अनइंस्टॉल नहीं किया जा सकता

; *** Uninstallation phase messages
ConfirmDeleteSharedFileTitle=साझा फ़ाइल हटाएँ?
ConfirmDeleteSharedFile2=सिस्टम के अनुसार निम्न साझा फ़ाइल अब किसी भी प्रोग्राम के उपयोग में नहीं है। क्या आप चाहते हैं कि अनइंस्टॉल इस साझा फ़ाइल को हटा दे?%n%nयदि कोई प्रोग्राम अब भी इस फ़ाइल का उपयोग कर रहा है और इसे हटा दिया जाता है, तो वे प्रोग्राम ठीक से काम करना बंद कर सकते हैं। यदि आप निश्चित नहीं हैं, तो “नहीं” चुनें। फ़ाइल को अपने सिस्टम पर रहने देने से कोई नुकसान नहीं होगा।
SharedFileNameLabel=फ़ाइल का नाम:
SharedFileLocationLabel=स्थान:
WizardUninstalling=अनइंस्टॉल की स्थिति
StatusUninstalling=%1 अनइंस्टॉल हो रहा है...

; *** Shutdown block reasons
ShutdownBlockReasonInstallingApp=%1 इंस्टॉल हो रहा है।
ShutdownBlockReasonUninstallingApp=%1 अनइंस्टॉल हो रहा है।

; The custom messages below aren't used by Setup itself, but if you make
; use of them in your scripts, you'll want to translate them.

[CustomMessages]

NameAndVersion=%1 वर्शन %2
AdditionalIcons=अतिरिक्त शॉर्टकट:
CreateDesktopIcon=डेस्कटॉप शॉर्टकट बनाएँ(&D)
CreateQuickLaunchIcon=क्विक लॉन्च शॉर्टकट बनाएँ(&Q)
ProgramOnTheWeb=वेब पर %1
UninstallProgram=%1 अनइंस्टॉल करें
LaunchProgram=%1 लॉन्च करें
AssocFileExtension=%1 को %2 फ़ाइल एक्सटेंशन से संबद्ध करें(&A)
AssocingFileExtension=%1 को %2 फ़ाइल एक्सटेंशन से संबद्ध किया जा रहा है...
AutoStartProgramGroupDescription=स्टार्टअप:
AutoStartProgram=%1 को स्वचालित रूप से प्रारंभ करें
AddonHostProgramNotFound=आपके द्वारा चुने गए फ़ोल्डर में %1 नहीं मिला।%n%nक्या आप फिर भी जारी रखना चाहते हैं?
