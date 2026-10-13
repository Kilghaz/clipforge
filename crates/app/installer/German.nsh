; German texts for cargo-packager's own installer pages (reinstall page,
; "app is running" prompts, desktop shortcut, uninstaller options).
; cargo-packager 0.11 ships no German file; keys follow its English.nsh.
; Saved as UTF-8 with BOM so makensis reads the umlauts correctly.
; "older" and "unknown" fill $R4 in "Eine $R4 Version ...", hence the inflection.
LangString addOrReinstall ${LANG_GERMAN} "Komponenten hinzufügen/neu installieren"
LangString alreadyInstalled ${LANG_GERMAN} "Bereits installiert"
LangString alreadyInstalledLong ${LANG_GERMAN} "${PRODUCTNAME} ${VERSION} ist bereits installiert. Wählen Sie den gewünschten Vorgang aus und klicken Sie auf Weiter, um fortzufahren."
LangString appRunning ${LANG_GERMAN} "${PRODUCTNAME} wird ausgeführt. Bitte schließen Sie das Programm und versuchen Sie es erneut."
LangString appRunningOkKill ${LANG_GERMAN} "${PRODUCTNAME} wird ausgeführt.$\nKlicken Sie auf OK, um das Programm zu beenden."
LangString chooseMaintenanceOption ${LANG_GERMAN} "Wählen Sie die gewünschte Wartungsoption aus."
LangString choowHowToInstall ${LANG_GERMAN} "Wählen Sie aus, wie ${PRODUCTNAME} installiert werden soll."
LangString createDesktop ${LANG_GERMAN} "Desktopverknüpfung erstellen"
LangString dontUninstall ${LANG_GERMAN} "Nicht deinstallieren"
LangString dontUninstallDowngrade ${LANG_GERMAN} "Nicht deinstallieren (ein Downgrade ohne Deinstallation ist bei diesem Installationsprogramm deaktiviert)"
LangString failedToKillApp ${LANG_GERMAN} "${PRODUCTNAME} konnte nicht beendet werden. Bitte schließen Sie das Programm und versuchen Sie es erneut."
LangString installingWebview2 ${LANG_GERMAN} "WebView2 wird installiert..."
LangString newerVersionInstalled ${LANG_GERMAN} "Eine neuere Version von ${PRODUCTNAME} ist bereits installiert. Es wird nicht empfohlen, eine ältere Version zu installieren. Wenn Sie diese ältere Version wirklich installieren möchten, deinstallieren Sie besser zuerst die installierte Version. Wählen Sie den gewünschten Vorgang aus und klicken Sie auf Weiter, um fortzufahren."
LangString older ${LANG_GERMAN} "ältere"
LangString olderOrUnknownVersionInstalled ${LANG_GERMAN} "Eine $R4 Version von ${PRODUCTNAME} ist auf Ihrem System installiert. Es wird empfohlen, die installierte Version vor der Installation zu deinstallieren. Wählen Sie den gewünschten Vorgang aus und klicken Sie auf Weiter, um fortzufahren."
LangString silentDowngrades ${LANG_GERMAN} "Downgrades sind bei diesem Installationsprogramm deaktiviert. Die unbeaufsichtigte Installation kann nicht fortgesetzt werden. Bitte verwenden Sie stattdessen das Installationsprogramm mit grafischer Oberfläche.$\n"
LangString unableToUninstall ${LANG_GERMAN} "Deinstallation nicht möglich."
LangString uninstallApp ${LANG_GERMAN} "${PRODUCTNAME} deinstallieren"
LangString uninstallBeforeInstalling ${LANG_GERMAN} "Vor der Installation deinstallieren"
LangString unknown ${LANG_GERMAN} "unbekannte"
LangString deleteAppData ${LANG_GERMAN} "Anwendungsdaten löschen"
