<script>
    import AnimatedModal from './AnimatedModal.svelte';
    import SelectMenu from './SelectMenu.svelte';
    import SidebarResizeHandle from './SidebarResizeHandle.svelte';
    import {
        passwordsStore,
        isPasswordsUnlocked,
        passwordsList,
        passwordCategories,
        rememberSession,
    } from "../stores/passwords.js";
    import { currentView } from "../stores/tasks.js";
    import { showConfirm, showAlert, showToast } from "../stores/modal.js";
    import { generatePassword } from "../utils/crypto.js";
    import { validateMasterPassword } from "../utils/master-password-policy.js";
    import { readPendingErase } from "../utils/vault-protection.js";
    import { filterPasswordEntries } from "../utils/passwords-search.js";
    import { MAX_PASSWORD_CATEGORY_LENGTH } from "../utils/password-categories.js";
    import {
        isDeviceBindingSupported,
        validatePinFormat,
        MAX_PIN_ATTEMPTS,
    } from "../utils/device-auth.js";
    import { exportToCSV, exportToEncryptedJSON } from "../utils/export.js";
    import { onMount, onDestroy, tick } from "svelte";
    import { fly } from "svelte/transition";
    import CryptoJS from "crypto-js";
    import { _ } from 'svelte-i18n';
    import { get as getI18n } from 'svelte/store';
    import ImportConflictModal from './ImportConflictModal.svelte';
    import { normalizeImportRow, classifyImport, pendingDecisions, buildImportPlan } from '../utils/password-import-merge.js';

    let masterPassword = "";
    let confirmPassword = "";
    let unlockPassword = "";
    let unlockPasswordInput;
    let showSetupModal = false;
    let showUnlockModal = false;
    let unlockBusy = false;
    let changingMaster = false;
    let unlockError = "";

    // --- Device binding / PIN / recovery ---
    let deviceBindingSupported = false;
    let deviceBindingEnabled = false;
    let pinEnabled = false;
    let pinAttemptsRemaining = MAX_PIN_ATTEMPTS;
    let unlockMode = "password"; // "password" | "pin"
    let unlockPin = "";
    let pinError = "";

    let showPinSetupModal = false;
    let newPin = "";
    let confirmPin = "";

    let showRecoveryCodeModal = false;
    let recoveryCodeToShow = "";

    let showRecoverModal = false;
    let recoverCode = "";
    let recoverMasterPassword = "";

    // Biometric is Android-only; on every other build it stays unsupported.
    let biometricSupported = false;
    let biometricEnabled = false;
    let biometricBusy = false;
    let biometricError = "";
    let showBiometricSetupModal = false;
    let biometricSetupPin = "";

    function refreshSecurityState() {
        deviceBindingEnabled = passwordsStore.isDeviceBindingEnabled();
        pinEnabled = passwordsStore.isPinEnabled();
        pinAttemptsRemaining = passwordsStore.getPinAttemptsRemaining();
        biometricEnabled = passwordsStore.isBiometricEnabled();
    }
    let showAddModal = false;
    let showEditModal = false;
    let showNewPassword = false;
    let showEditPassword = false;
    let showExportModal = false;
    let searchQuery = "";
    let selectedCategory = "__ALL__";
    let categoryListEl;
    let categoryPill = { top: 0, height: 0, ready: false };

    function measureCategoryPill() {
        const active = categoryListEl?.querySelector('[data-category-button][data-active="true"]');
        if (!active) return;
        categoryPill = { top: active.offsetTop, height: active.offsetHeight, ready: true };
    }
    let showPasswordValue = {};
    let editingPassword = null;
    let showSidebar = false;
    let showCustomCategoryModal = false;
    let customCategoryOrigin = null;
    let customCategoryName = "";
    let customCategoryError = "";
    let customCategoryTarget = "filter";
    let customCategoryInput;
    let showExportMenu = false;
    let isMobile = false;
    let selectedPasswordIds = new Set();
    let selectMode = false;
    let fileInput;
    let importFileInput;
    let importPasswordInput = "";
    let importAttempts = 0;
    let importData = null;
    let isImporting = false;
    let showImportPasswordModal = false;
    let importProgress = 0;
    let importTotal = 0;
    let showImportProgress = false;
    let showConflictModal = false;
    let conflictItems = [];
    let pendingClassification = null;
    let pendingImportSource = '';
    let canUndoImport = false;
    let displayCount = 50;
    let searchTimer;
    let deferredQuery = "";
    let decryptedCache = {};
    let exportMenuHandler = null;
    let showChangeMasterPasswordModal = false;
let oldMasterPassword = "";
let newMasterPassword = "";
let confirmNewMasterPassword = "";

    let newPassword = {
        title: "",
        username: "",
        password: "",
        url: "",
        category: getI18n(_)('passwords.categories.default') || 'Default',        notes: "",
    };

    let passwordGenOptions = {
        length: 16,
        includeUppercase: true,
        includeLowercase: true,
        includeNumbers: true,
        includeSymbols: true,
    };

    function reopenPasswordUnlock() {
        if ($isPasswordsUnlocked || showUnlockModal) return;
        if (!passwordsStore.hasMasterPassword()) {
            showSetupModal = true;
            return;
        }
        unlockMode = pinEnabled ? "pin" : "password";
        showUnlockModal = true;
        tick().then(() => unlockPasswordInput?.focus());
    }

    function handlePasswordSurfaceClick(event) {
        if (event.target?.closest?.('[role="dialog"]')) return;
        reopenPasswordUnlock();
    }

    onMount(() => {
        isMobile = window.innerWidth < 768;
        const resizeHandler = () => {
            isMobile = window.innerWidth < 768;
        };
        const reopenHandler = () => reopenPasswordUnlock();
        window.addEventListener("resize", resizeHandler);
        window.addEventListener('workplan:passwords-entry', reopenHandler);

        passwordsStore.load();

        (async () => {
            deviceBindingSupported = await isDeviceBindingSupported();
            biometricSupported = await passwordsStore.isBiometricSupported();
            refreshSecurityState();

            if (!passwordsStore.hasMasterPassword()) {
                showSetupModal = true;
                return;
            }
            if ($isPasswordsUnlocked) return;

            if ($rememberSession && passwordsStore.isSessionValid()) {
                if (await passwordsStore.restoreSession()) return;
            }

            // Offer the PIN pad first when one is enrolled.
            unlockMode = pinEnabled ? "pin" : "password";
            showUnlockModal = true;
            await tick();
            unlockPasswordInput?.focus();

            // With biometrics enrolled, prompt straight away so the common case is
            // a single tap. Any failure just leaves the PIN/password form visible.
            if (biometricEnabled && biometricSupported) {
                await unlockWithBiometric({ silent: true });
            }
        })();

        return () => {
            window.removeEventListener("resize", resizeHandler);
            window.removeEventListener('workplan:passwords-entry', reopenHandler);
        };
    });

    onDestroy(() => {
        clearTimeout(searchTimer);
        if (exportMenuHandler) {
            document.removeEventListener("click", exportMenuHandler);
            exportMenuHandler = null;
        }
    });

    function nextPasswordPage() {
        displayCount = Math.min(displayCount + 50, Math.ceil(filteredPasswords.length / 50) * 50);
    }

    $: {
        clearTimeout(searchTimer);
        const query = searchQuery;
        searchTimer = setTimeout(() => { deferredQuery = query; displayCount = 50; }, 120);
    }

    $: if (selectedCategory) {
        displayCount = 50;
        decryptedCache = {};
        showPasswordValue = {};
    }

    function getDecryptedPassword(id, encryptedPassword) {
        if (decryptedCache[id]) {
            return decryptedCache[id];
        }
        const decrypted = passwordsStore.decryptPassword(encryptedPassword);
        if (decrypted) {
            decryptedCache[id] = decrypted;
        }
        return decrypted;
    }

    async function setupMasterPassword() {
        const t = getI18n(_);
        if (masterPassword.length < 8) {
            showAlert({
                title: t('common.warning'),
                message: t('passwords.master_too_short'),
                variant: "warning",
            });
            return;
        }
        if (masterPassword !== confirmPassword) {
            showAlert({
                title: t('common.warning'),
                message: t('passwords.master_mismatch'),
                variant: "warning",
            });
            return;
        }
        if (validateMasterPassword(masterPassword)) {
            showAlert({ title: t('common.warning'), message: t('passwords.master_weak'), variant: "warning" });
            return;
        }
        try { await passwordsStore.setMasterPassword(masterPassword); }
        catch (error) { showAlert({ message: error.message, variant: "danger" }); return; }
        showSetupModal = false;
        masterPassword = "";
        confirmPassword = "";
    }

    async function unlockWithPin() {
        const t = getI18n(_);
        pinError = "";

        const result = await passwordsStore.unlockWithPin(unlockPin);
        refreshSecurityState();

        if (result.success) {
            showUnlockModal = false;
            unlockPin = "";
            decryptedCache = {};
            return;
        }

        unlockPin = "";

        if (result.error === "locked_out" || result.error === "not_enabled") {
            // The wrapper is gone; only the master password can open the vault now.
            unlockMode = "password";
            pinError = "";
            showAlert({
                title: t("common.warning"),
                message: t("passwords.pin_locked_out"),
                variant: "danger",
            });
            return;
        }

        if (result.error === "no_device_key") {
            unlockMode = "password";
            showAlert({
                title: t("common.warning"),
                message: t("passwords.device_binding_unsupported"),
                variant: "danger",
            });
            return;
        }

        pinError = t("passwords.pin_wrong", {
            values: { count: result.attemptsRemaining },
        });
    }

    function switchToPasswordUnlock() {
        unlockMode = "password";
        unlockPin = "";
        pinError = "";
        tick().then(() => unlockPasswordInput?.focus());
    }

    async function handleEnableDeviceBinding() {
        const t = getI18n(_);
        if (!deviceBindingSupported) {
            showAlert({
                title: t("common.warning"),
                message: t("passwords.device_binding_unsupported"),
                variant: "warning",
            });
            return;
        }

        const confirmed = await showConfirm({
            title: t("passwords.device_binding"),
            message: t("passwords.device_binding_enable_confirm"),
        });
        if (!confirmed) return;

        const result = await passwordsStore.enableDeviceBinding();
        refreshSecurityState();

        if (!result.success) {
            showAlert({
                title: t("common.warning"),
                message: result.error,
                variant: "danger",
            });
            return;
        }

        decryptedCache = {};
        recoveryCodeToShow = result.recoveryCode;
        showRecoveryCodeModal = true;
    }

    async function handleDisableDeviceBinding() {
        const t = getI18n(_);
        const confirmed = await showConfirm({
            title: t("passwords.device_binding"),
            message: t("passwords.device_binding_disable_confirm"),
            variant: "danger",
        });
        if (!confirmed) return;

        const result = await passwordsStore.disableDeviceBinding();
        refreshSecurityState();
        decryptedCache = {};

        showToast({
            message: result.success ? t("passwords.device_binding_off") : result.error,
            type: result.success ? "success" : "error",
        });
    }

    async function handleRegenerateRecoveryCode() {
        const t = getI18n(_);
        const result = await passwordsStore.regenerateRecoveryCode();
        if (!result.success) {
            showAlert({
                title: t("common.warning"),
                message: result.error,
                variant: "danger",
            });
            return;
        }
        recoveryCodeToShow = result.recoveryCode;
        showRecoveryCodeModal = true;
    }

    async function copyRecoveryCode() {
        const t = getI18n(_);
        try {
            await navigator.clipboard.writeText(recoveryCodeToShow);
            showToast({ message: t("passwords.recovery_code_copied"), type: "success" });
        } catch {
            // Clipboard can be unavailable; the code is on screen regardless.
        }
    }

    function openPinSetup() {
        newPin = "";
        confirmPin = "";
        showPinSetupModal = true;
    }

    async function handleSetPin() {
        const t = getI18n(_);

        const format = validatePinFormat(newPin);
        if (!format.valid) {
            showAlert({
                title: t("common.warning"),
                message: format.error,
                variant: "warning",
            });
            return;
        }
        if (newPin !== confirmPin) {
            showAlert({
                title: t("common.warning"),
                message: t("passwords.pin_mismatch"),
                variant: "warning",
            });
            return;
        }

        const result = await passwordsStore.enablePin(newPin);
        refreshSecurityState();

        if (!result.success) {
            showAlert({
                title: t("common.warning"),
                message: result.error,
                variant: "danger",
            });
            return;
        }

        showPinSetupModal = false;
        newPin = "";
        confirmPin = "";
        showToast({ message: t("passwords.pin_enabled"), type: "success" });
    }

    function handleRemovePin() {
        const t = getI18n(_);
        passwordsStore.disablePin();
        refreshSecurityState();
        showToast({ message: t("passwords.pin_removed"), type: "success" });
    }

    function openBiometricSetup() {
        biometricSetupPin = "";
        showBiometricSetupModal = true;
    }

    async function handleEnableBiometric() {
        const t = getI18n(_);
        const result = await passwordsStore.enableBiometric(biometricSetupPin);
        refreshSecurityState();

        if (!result.success) {
            showAlert({
                title: t("common.warning"),
                message:
                    result.error === "wrong_pin"
                        ? t("passwords.pin_wrong", {
                              values: { count: passwordsStore.getPinAttemptsRemaining() },
                          })
                        : t("passwords.biometric_failed"),
                variant: "danger",
            });
            return;
        }

        showBiometricSetupModal = false;
        biometricSetupPin = "";
        showToast({ message: t("passwords.biometric_enabled"), type: "success" });
    }

    function handleRemoveBiometric() {
        const t = getI18n(_);
        passwordsStore.disableBiometric();
        refreshSecurityState();
        showToast({ message: t("passwords.biometric_removed"), type: "success" });
    }

    /**
     * Biometric unlock. On cancel we stay on whatever unlock form is showing so the
     * user can fall back to PIN or the master password.
     */
    async function unlockWithBiometric({ silent = false } = {}) {
        if (biometricBusy) return;
        const t = getI18n(_);
        biometricBusy = true;
        if (!silent) biometricError = "";
        try {
            const result = await passwordsStore.unlockWithBiometric(
                t("passwords.biometric_unlock"),
            );

            if (result.success) {
                showUnlockModal = false;
                unlockPin = "";
                unlockPassword = "";
                decryptedCache = {};
                refreshSecurityState();
                return;
            }

            refreshSecurityState();
            if (result.error === "cancelled") return;

            // A lockout destroys the PIN (and with it biometric), so surface that the
            // master password is now the only way in.
            if (!silent) {
                biometricError = pinEnabled
                    ? t("passwords.biometric_failed")
                    : t("passwords.pin_locked_out");
            }
            if (!pinEnabled) unlockMode = "password";
        } finally {
            biometricBusy = false;
        }
    }

    async function handleBiometricUnlock() {
        await unlockWithBiometric();
    }

    async function handleRecoverWithCode() {
        const t = getI18n(_);
        let result;
        try {
            result = await passwordsStore.recoverWithCode(recoverCode, recoverMasterPassword);
        } catch (error) {
            if (!readPendingErase()) showAlert({ message: error.message, variant: "danger" });
            return;
        }
        if (readPendingErase()) return;
        refreshSecurityState();

        if (!result.success) {
            showAlert({
                title: t("passwords.recover_failed"),
                message: result.error,
                variant: "danger",
            });
            return;
        }

        showRecoverModal = false;
        showUnlockModal = false;
        recoverCode = "";
        recoverMasterPassword = "";
        decryptedCache = {};

        showToast({ message: t("passwords.recover_success"), type: "success" });
        recoveryCodeToShow = result.recoveryCode;
        showRecoveryCodeModal = true;
    }

    async function unlockVault() {
        if (unlockBusy || !unlockPassword) return;
        const t = getI18n(_);
        unlockBusy = true;
        unlockError = "";
        try {
            if (await passwordsStore.unlock(unlockPassword)) {
                showUnlockModal = false;
                unlockPassword = "";
                decryptedCache = {};
                refreshSecurityState();
            } else if (!readPendingErase()) {
                unlockError = t('passwords.master_wrong');
                const protection = passwordsStore.getProtection();
                if (protection.enabled && protection.lockedUntil > Date.now()) {
                    unlockError = t('passwords.protection_cooldown', { values: { minutes: Math.ceil((protection.lockedUntil - Date.now()) / 60000) } });
                }
            }
        } catch (error) {
            if (!readPendingErase()) unlockError = error.message;
        } finally { unlockBusy = false; }
    }

    async function handleForgotPassword() {
        const t = getI18n(_);
        const confirmed = await showConfirm({
            title: t('passwords.clear_title'),
            message: t('passwords.clear_confirm'),
            confirmText: t('passwords.clear_confirm_btn'),
            cancelText: t('common.cancel'),
            variant: "danger",
        });
        if (confirmed) {
            passwordsStore.clearAll();
            showUnlockModal = false;
            showSetupModal = true;
            decryptedCache = {};
            showToast({ message: t('settings.clear_success'), type: "info" });
        }
        // Cancelling means "keep my vault": stay on the unlock form.
    }

    function lockVault() {
        closeExportMenu();
        passwordsStore.lock();
        // Always bring the unlock form back; otherwise "remember session" left
        // the vault area blank with no way to unlock it.
        unlockMode = pinEnabled ? "pin" : "password";
        showUnlockModal = true;
        tick().then(() => unlockPasswordInput?.focus());
        selectedPasswordIds.clear();
        selectMode = false;
        decryptedCache = {};
        showPasswordValue = {};
    }

    function openAddModal() {
        closeExportMenu();
        newPassword = {
            title: "",
            username: "",
            password: "",
            url: "",
            category: selectedCategory !== "__ALL__" ? selectedCategory : $passwordCategories[0],
            notes: "",
        };
        showAddModal = true;
    }

    async function openCustomCategory(target = "filter", event) {
        const trigger = event?.currentTarget;
        customCategoryOrigin = trigger?.getBoundingClientRect() || null;
        customCategoryTarget = target;
        customCategoryName = "";
        customCategoryError = "";
        showCustomCategoryModal = true;
        await tick();
        customCategoryInput?.focus();
    }

    function addCustomCategory() {
        const t = getI18n(_);
        let result;
        try {
            result = passwordsStore.addCategory(customCategoryName);
        } catch {
            customCategoryError = t('passwords.category_save_failed');
            return;
        }
        if (!result.success) {
            customCategoryError = t(`passwords.${result.error}`);
            return;
        }
        if (customCategoryTarget === "new") newPassword.category = result.category;
        else if (customCategoryTarget === "edit" && editingPassword) editingPassword.category = result.category;
        else selectCategory(result.category);
        showCustomCategoryModal = false;
        showToast({ message: t('passwords.category_added'), type: "success" });
    }

    function addPassword() {
        const t = getI18n(_);
        if (!newPassword.title || !newPassword.password) {
            showAlert({
                title: t('common.warning'),
                message: t('passwords.title_required'),
                variant: "warning",
            });
            return;
        }
        passwordsStore.addPassword(newPassword);
        showAddModal = false;
        showToast({ message: t('passwords.password_added'), type: "success" });
    }

    function openEditModal(password) {
        closeExportMenu();
        editingPassword = { ...password };
        editingPassword.password =
            getDecryptedPassword(password.id, password.password) || "";
        showEditModal = true;
    }

    function updatePassword() {
        if (!editingPassword) return;
        const t = getI18n(_);
        if (!editingPassword.title || !editingPassword.password) {
            showAlert({
                title: t('common.warning'),
                message: t('passwords.title_required'),
                variant: "warning",
            });
            return;
        }
        passwordsStore.updatePassword(editingPassword.id, editingPassword);
        delete decryptedCache[editingPassword.id];
        showEditModal = false;
        editingPassword = null;
        showToast({ message: t('passwords.password_updated'), type: "success" });
    }

    async function deletePassword(id) {
        const t = getI18n(_);
        const confirmed = await showConfirm({
            title: t('passwords.delete_password'),
            message: t('passwords.delete_confirm'),
            confirmText: t('common.delete'),
            cancelText: t('common.cancel'),
            variant: "danger",
        });
        if (confirmed) {
            passwordsStore.deletePassword(id);
            selectedPasswordIds.delete(id);
            selectedPasswordIds = selectedPasswordIds;
            delete decryptedCache[id];
            delete showPasswordValue[id];
            showToast({ message: t('passwords.password_deleted'), type: "success" });
        }
    }

    function generateNewPassword(target = "new") {
        const generated = generatePassword(
            passwordGenOptions.length,
            passwordGenOptions,
        );
        if (target === "new") {
            newPassword.password = generated;
        } else if (target === "edit") {
            editingPassword.password = generated;
        }
    }

    function togglePasswordVisibility(id, encryptedPassword) {
        if (showPasswordValue[id]) {
            showPasswordValue[id] = false;
            delete decryptedCache[id];
        } else {
            getDecryptedPassword(id, encryptedPassword);
            showPasswordValue[id] = true;
        }
        showPasswordValue = { ...showPasswordValue };
    }

    function copyToClipboard(text) {
        if (navigator.clipboard) {
            navigator.clipboard.writeText(text);
            showToast({ message: getI18n(_)('common.copied'), type: "success" });
        }
    }

    function copyPassword(id, encryptedPassword) {
        const decrypted = getDecryptedPassword(id, encryptedPassword);
        if (decrypted) {
            copyToClipboard(decrypted);
        }
    }

    function toggleSelectMode() {
        closeExportMenu();
        selectMode = !selectMode;
        if (!selectMode) {
            selectedPasswordIds.clear();
            selectedPasswordIds = selectedPasswordIds;
        }
    }

    function togglePasswordSelection(id) {
        if (selectedPasswordIds.has(id)) {
            selectedPasswordIds.delete(id);
        } else {
            selectedPasswordIds.add(id);
        }
        selectedPasswordIds = selectedPasswordIds;
    }

    function selectAllPasswords() {
        filteredPasswords.forEach((p) => selectedPasswordIds.add(p.id));
        selectedPasswordIds = selectedPasswordIds;
    }

    function deselectAllPasswords() {
        selectedPasswordIds.clear();
        selectedPasswordIds = selectedPasswordIds;
    }

    function openExportModal() {
        const t = getI18n(_);
        if (selectMode && selectedPasswordIds.size === 0) {
            showAlert({
                title: t('passwords.no_selected'),
                message: t('passwords.select_first'),
                variant: "warning",
            });
            return;
        }
        closeExportMenu();
        showExportModal = true;
    }

    function triggerImport() {
        closeExportMenu();
        importFileInput?.click();
    }

    function closeExportMenu() {
        showExportMenu = false;
    }

    function openChangeMasterPasswordModal() {
    closeExportMenu();
    oldMasterPassword = "";
    newMasterPassword = "";
    confirmNewMasterPassword = "";
    showChangeMasterPasswordModal = true;
}

async function handleChangeMasterPassword() {
    if (changingMaster) return;
    const t = getI18n(_);
    if (!oldMasterPassword) {
        showAlert({
            title: t('passwords.enter_master_title'),
            message: t('passwords.enter_master'),
            variant: "warning",
        });
        return;
    }

    if (newMasterPassword.length < 8) {
        showAlert({
            title: t('passwords.password_too_short_title'),
            message: t('passwords.master_too_short'),
            variant: "warning",
        });
        return;
    }

    if (newMasterPassword !== confirmNewMasterPassword) {
        showAlert({
            title: t('passwords.password_mismatch_title'),
            message: t('passwords.master_mismatch'),
            variant: "warning",
        });
        return;
    }

    if (validateMasterPassword(newMasterPassword)) {
        showAlert({ message: t("passwords.master_weak"), variant: "warning" });
        return;
    }
    changingMaster = true;
    let result;
    try {
        result = await passwordsStore.changeMasterPassword(oldMasterPassword, newMasterPassword);
    } catch (error) {
        result = { success: false, error: String(error?.message || error || '主密码修改失败') };
    } finally { changingMaster = false; }
    if (readPendingErase()) return;

    if (result.success) {
        showChangeMasterPasswordModal = false;
        oldMasterPassword = "";
        newMasterPassword = "";
        confirmNewMasterPassword = "";
        decryptedCache = {};
        showPasswordValue = {};
        showToast({ message: t('passwords.master_changed'), type: "success" });
    } else {
        showAlert({
            title: t('passwords.change_failed'),
            message: result.error,
            variant: "danger",
        });
    }
}

    function menuMotionDuration() {
        if (typeof document !== 'undefined' && document.documentElement.classList.contains('reduce-animations')) return 0;
        if (typeof window !== 'undefined' && window.matchMedia?.('(prefers-reduced-motion: reduce)')?.matches) return 0;
        return 150;
    }

    function toggleExportMenu(event) {
        event?.stopPropagation();
        showExportMenu = !showExportMenu;
    }

    async function handleExport(format, useEncryption = false) {
        const t = getI18n(_);
        showExportModal = false;
        const idsToExport =
            selectMode && selectedPasswordIds.size > 0
                ? Array.from(selectedPasswordIds)
                : null;
        const decrypted = passwordsStore.getDecryptedPasswords(idsToExport);
        if (decrypted.length === 0) {
            showToast({ message: t('passwords.no_export'), type: "warning" });
            return;
        }
        const masterPass = useEncryption
            ? passwordsStore.getMasterPassword()
            : "";
        const timestamp = new Date().toISOString().split("T")[0];
        try {
            if (format === "csv") {
                const data = decrypted.map((p) => ({
                    标题: p.title,
                    用户名: p.username,
                    密码: p.password,
                    网址: p.url,
                    分类: p.category,
                    备注: p.notes,
                    创建时间: p.createdAt,
                    更新时间: p.updatedAt,
                }));
                const result = await exportToCSV(data, `passwords_${timestamp}.csv`, {
                    showToast,
                });
                if (result.cancelled) return;
                if (!result.success) throw new Error(result.error);
            } else if (format === "json") {
                const result = await exportToEncryptedJSON(
                    decrypted,
                    `passwords_${timestamp}.json`,
                    masterPass,
                    { showToast },
                );
                if (result.cancelled) return;
                if (!result.success) throw new Error(result.error);
            }
            if (selectMode) {
                selectedPasswordIds.clear();
                selectedPasswordIds = selectedPasswordIds;
                selectMode = false;
            }
        } catch (e) {
            showToast({ message: t('passwords.export_failed', { values: { error: e.message } }), type: "error" });
        }
    }

    async function handleImportFile(event) {
        const t = getI18n(_);
        const file = event.target.files?.[0];
        if (!file) return;
        isImporting = true;
        const fileName = file.name.toLowerCase();
        try {
            if (fileName.endsWith(".xlsx") || fileName.endsWith(".xls")) {
                await importFromExcel(file);
            } else if (fileName.endsWith(".csv")) {
                await importFromCSV(file);
            } else if (fileName.endsWith(".json")) {
                await importFromJSON(file);
            } else {
                showToast({
                    message: t('passwords.unsupported_format'),
                    type: "error",
                });
            }
        } catch (e) {
            showToast({ message: t('passwords.import_failed', { values: { error: e.message } }), type: "error" });
        } finally {
            isImporting = false;
            if (importFileInput) importFileInput.value = "";
        }
    }

    async function importFromExcel(file) {
        const t = getI18n(_);
        const ExcelJS = await import("exceljs");
        const workbook = new ExcelJS.Workbook();
        const buffer = await file.arrayBuffer();
        await workbook.xlsx.load(buffer);

        const worksheet = workbook.worksheets[0];
        if (!worksheet) {
            showToast({ message: t('passwords.excel_empty'), type: "error" });
            return;
        }

        const jsonData = [];
        const headers = [];

        worksheet.eachRow((row, rowNumber) => {
            if (rowNumber === 1) {
                row.eachCell((cell, colNumber) => {
                    headers[colNumber - 1] = String(cell.value || "");
                });
            } else {
                const rowData = {};
                row.eachCell((cell, colNumber) => {
                    const header = headers[colNumber - 1];
                    if (header) {
                        rowData[header] =
                            cell.value !== null && cell.value !== undefined
                                ? String(cell.value)
                                : "";
                    }
                });
                if (Object.keys(rowData).length > 0) {
                    jsonData.push(rowData);
                }
            }
        });

        await processImportedDataAsync(jsonData);
    }

    async function importFromCSV(file) {
        const t = getI18n(_);
        const text = (await file.text()).replace(/^\uFEFF/, "");
        const rows = parseCSV(text);
        if (rows.length < 2) {
            showToast({ message: t('passwords.csv_empty'), type: "error" });
            return;
        }
        const headers = rows[0].map((header) => String(header || "").trim());
        const data = [];
        for (let i = 1; i < rows.length; i++) {
            const values = rows[i];
            const row = {};
            headers.forEach((header, index) => {
                if (header) row[header] = values[index] ?? "";
            });
            if (Object.keys(row).length > 0) data.push(row);
        }
        await processImportedDataAsync(data);
    }

    // RFC 4180-ish parser: handles quoted commas, escaped quotes, CRLF and
    // multiline quoted notes (common in 1Password exports).
    function parseCSV(text) {
        const rows = [];
        let row = [];
        let field = "";
        let inQuotes = false;
        for (let i = 0; i < text.length; i++) {
            const char = text[i];
            if (inQuotes) {
                if (char === '"') {
                    if (text[i + 1] === '"') {
                        field += '"';
                        i++;
                    } else {
                        inQuotes = false;
                    }
                } else {
                    field += char;
                }
                continue;
            }
            if (char === '"') {
                inQuotes = true;
            } else if (char === ",") {
                row.push(field);
                field = "";
            } else if (char === "\n") {
                row.push(field);
                field = "";
                if (row.some((value) => String(value).trim() !== "")) rows.push(row);
                row = [];
            } else if (char !== "\r") {
                field += char;
            }
        }
        if (field.length > 0 || row.length > 0) {
            row.push(field);
            if (row.some((value) => String(value).trim() !== "")) rows.push(row);
        }
        return rows;
    }

    async function importFromJSON(file) {
        const t = getI18n(_);
        const text = await file.text();
        try {
            const json = JSON.parse(text);
            if (json.encrypted) {
                importData = json;
                importAttempts = 0;
                importPasswordInput = "";
                showImportPasswordModal = true;
            } else if (Array.isArray(json)) {
                await processImportedDataAsync(json);
            } else {
                showToast({ message: t('passwords.json_invalid'), type: "error" });
            }
        } catch (e) {
            showToast({
                message: t('passwords.json_parse_failed', { values: { error: e.message } }),
                type: "error",
            });
        }
    }

    function verifyImportPassword() {
        const t = getI18n(_);
        if (!importPasswordInput || !importData) return;
        try {
            const decrypted = CryptoJS.AES.decrypt(
                importData.data,
                importPasswordInput,
            ).toString(CryptoJS.enc.Utf8);
            if (!decrypted) {
                throw new Error(t('passwords.decrypt_failed'));
            }
            const data = JSON.parse(decrypted);
            showImportPasswordModal = false;
            importData = null;
            importPasswordInput = "";
            importAttempts = 0;
            processImportedDataAsync(data);
        } catch (e) {
            importAttempts++;
            if (importAttempts >= 3) {
                showToast({
                    message: t('passwords.too_many_attempts'),
                    type: "error",
                });
                showImportPasswordModal = false;
                importData = null;
                importAttempts = 0;
            } else {
                showToast({
                    message: t('passwords.wrong_password', { values: { remaining: 3 - importAttempts } }),
                    type: "error",
                });
            }
            importPasswordInput = "";
        }
    }

    function cancelImportPassword() {
        showImportPasswordModal = false;
        importData = null;
        importPasswordInput = "";
        importAttempts = 0;
    }

    // Incremental import: classify against decrypted local entries, ask only
    // when something actually differs, then apply in one encrypted write.
    async function processImportedDataAsync(data, source = 'file') {
        const t = getI18n(_);
        if (!Array.isArray(data) || data.length === 0) {
            showToast({ message: t('passwords.no_import_data'), type: "warning" });
            return;
        }
        const defaultCategory = t('passwords.categories.default') || 'Default';
        const incoming = data.map((row) => normalizeImportRow(row, defaultCategory)).filter(Boolean);
        if (incoming.length === 0) {
            showToast({ message: t('passwords.import_empty'), type: "warning" });
            return;
        }
        await new Promise((resolve) => setTimeout(resolve, 0));
        const classification = classifyImport(passwordsStore.getDecryptedPasswords(), incoming);
        pendingClassification = classification;
        pendingImportSource = source;
        const pending = pendingDecisions(classification);
        if (pending.length > 0) {
            conflictItems = pending;
            showConflictModal = true;
            return;
        }
        finishImport({});
    }

    function finishImport(decisions) {
        const t = getI18n(_);
        showConflictModal = false;
        if (!pendingClassification) return;
        const plan = { ...buildImportPlan(pendingClassification, decisions), source: pendingImportSource };
        pendingClassification = null;
        conflictItems = [];
        const result = passwordsStore.applyImportPlan(plan);
        decryptedCache = {};
        if (!result.success) {
            showToast({ message: t('passwords.import_failed', { values: { error: result.error } }), type: "error" });
            return;
        }
        canUndoImport = result.added + result.updated > 0;
        showToast({
            message: t('passwords.import_result', { values: { added: result.added, updated: result.updated, skipped: result.skipped } }),
            type: "success",
        });
    }

    function cancelConflictImport() {
        showConflictModal = false;
        pendingClassification = null;
        conflictItems = [];
    }

    function undoImport() {
        const t = getI18n(_);
        if (passwordsStore.undoLastImport()) {
            decryptedCache = {};
            showToast({ message: t('passwords.import_undone'), type: "info" });
        }
        canUndoImport = false;
    }

    // Pre-0.5.31 path, kept unused for one release as a reference/rollback.
    async function processImportedDataLegacy(data) {
        const t = getI18n(_);
        if (!Array.isArray(data) || data.length === 0) {
            showToast({ message: t('passwords.no_import_data'), type: "warning" });
            return;
        }

        const defaultCategory = t('passwords.categories.default') || 'Default';
        const validEntries = data
            .filter((item) => {
                const title =
                    item.title ||
                    item["标题"] ||
                    item.Title ||
                    item.name ||
                    item.Name ||
                    "";
                const password =
                    item.password || item["密码"] || item.Password || "";
                return title && password;
            })
            .map((item) => ({
                title:
                    item.title ||
                    item["标题"] ||
                    item.Title ||
                    item.name ||
                    item.Name ||
                    "",
                username:
                    item.username ||
                    item["用户名"] ||
                    item.Username ||
                    item.login ||
                    item.Login ||
                    "",
                password: item.password || item["密码"] || item.Password || "",
                url: item.url || item["网址"] || item.URL || item.Url || "",
                category:
                    item.category || item["分类"] || item.Category || defaultCategory,
                notes:
                    item.notes ||
                    item["备注"] ||
                    item.Notes ||
                    item.note ||
                    item.Note ||
                    "",
            }));

        if (validEntries.length === 0) {
            showToast({ message: t('passwords.import_empty'), type: "warning" });
            return;
        }

        importTotal = validEntries.length;
        importProgress = 0;
        showImportProgress = true;

        const BATCH_SIZE = 100;
        let imported = 0;

        for (let i = 0; i < validEntries.length; i += BATCH_SIZE) {
            const batch = validEntries.slice(i, i + BATCH_SIZE);
            await new Promise((resolve) => setTimeout(resolve, 0));
            const count = passwordsStore.addPasswordsBatch(batch);
            imported += count;
            importProgress = Math.min(i + BATCH_SIZE, validEntries.length);
            await new Promise((resolve) => setTimeout(resolve, 10));
        }

        showImportProgress = false;
        importProgress = 0;
        importTotal = 0;
        decryptedCache = {};

        if (imported > 0) {
            showToast({
                message: t('passwords.import_success', { values: { count: imported } }),
                type: "success",
            });
        }
    }

    async function clearAllPasswords() {
        const t = getI18n(_);
        closeExportMenu();
        const confirmed = await showConfirm({
            title: t('passwords.clear_title'),
            message: t('passwords.clear_confirm'),
            confirmText: t('passwords.clear_confirm_btn'),
            cancelText: t('common.cancel'),
            variant: "danger",
        });
        if (confirmed) {
            passwordsStore.clearAll();
            showSetupModal = true;
            decryptedCache = {};
            showPasswordValue = {};
            showToast({ message: t('passwords.all_cleared'), type: "info" });
        }
    }

    function selectCategory(category) {
        selectedCategory = category;
        tick().then(measureCategoryPill);
        displayCount = 50;
        decryptedCache = {};
        showPasswordValue = {};
        if (isMobile) showSidebar = false;
    }

    function toggleRememberSession() {
        const t = getI18n(_);
        closeExportMenu();
        passwordsStore.setRememberSession(!$rememberSession);
        showToast({
            message: $rememberSession ? t('passwords.session_on') : t('passwords.session_off'),
            type: "info",
        });
    }

    $: if (categoryListEl && (selectedCategory || $passwordCategories.length)) tick().then(measureCategoryPill);
    $: categoryOptions = $passwordCategories.map(category => ({ value: category, label: category }));
    // Entries can arrive without title/username/url (encrypted `meta` is only
    // merged after unlock, and older exports may omit fields). Filtering must
    // never throw here: a render error used to freeze the whole app.
    $: filteredPasswords = filterPasswordEntries($passwordsList, {
        query: deferredQuery,
        category: selectedCategory,
    });

    $: if (displayCount > Math.max(50, Math.ceil(filteredPasswords.length / 50) * 50)) {
        displayCount = Math.max(50, Math.ceil(filteredPasswords.length / 50) * 50);
    }

    $: displayedPasswords = filteredPasswords.slice(Math.max(0, displayCount - 50), displayCount);
    $: hasMore = displayCount < filteredPasswords.length;

    // Keep the document listener stable: writing the handler into a reactive
    // dependency re-triggered this block forever and leaked one listener per tick.
    function syncExportMenuOutsideHandler(menuOpen) {
        if (menuOpen) {
            if (exportMenuHandler) return;
            const handler = (e) => {
                const menu = document.querySelector(".export-menu-dropdown");
                const button = document.querySelector(".export-menu-button");
                if (
                    menu &&
                    button &&
                    !menu.contains(e.target) &&
                    !button.contains(e.target)
                ) {
                    closeExportMenu();
                }
            };
            exportMenuHandler = handler;
            setTimeout(() => {
                if (exportMenuHandler === handler) {
                    document.addEventListener("click", handler);
                }
            }, 0);
            return;
        }

        if (exportMenuHandler) {
            document.removeEventListener("click", exportMenuHandler);
            exportMenuHandler = null;
        }
    }

    $: syncExportMenuOutsideHandler(showExportMenu);
</script>

<input
    type="file"
    bind:this={importFileInput}
    on:change={handleImportFile}
    accept=".xlsx,.xls,.csv,.json"
    class="hidden"
/>

<div class="flex flex-col h-screen md:h-full overflow-hidden bg-slate-50" on:click={handlePasswordSurfaceClick} role="presentation">
    <header
        class="h-14 md:h-16 bg-white/90 backdrop-blur px-4 md:px-6 flex justify-between items-center z-10 sticky top-0 border-b border-slate-200 shrink-0"
    >
        <div class="flex items-center gap-2">
            {#if isMobile && $isPasswordsUnlocked}
                <button
                    on:click={() => (showSidebar = !showSidebar)}
                    class="p-2 text-slate-500 hover:bg-slate-100 rounded-lg"
                    aria-label="筛选条件"
                >
                    <i class="ph ph-funnel text-xl"></i>
                </button>
            {/if}
            <div>
                <h2 class="text-base md:text-lg font-bold text-amber-800">
                    {$_('passwords.title')}
                </h2>
                <div class="text-[10px] md:text-xs text-slate-500">
                    {#if $isPasswordsUnlocked}
                        {$_('passwords.count', { values: { count: filteredPasswords.length } })}
                    {:else}
                        {$_('passwords.subtitle')}
                    {/if}
                </div>
            </div>
        </div>
        {#if $isPasswordsUnlocked}
            <div class="flex items-center gap-1 md:gap-2">
                {#if selectMode}
                    <button
                        on:click={selectAllPasswords}
                        class="h-9 px-3 bg-blue-50 hover:bg-blue-100 text-blue-600 rounded-lg text-xs font-bold"
                    >
                        {$_('common.select_all')}
                    </button>
                    <button
                        on:click={deselectAllPasswords}
                        class="h-9 px-3 bg-slate-50 hover:bg-slate-100 text-slate-600 rounded-lg text-xs font-bold"
                    >
                        {$_('common.cancel')}
                    </button>
                    <span class="text-xs text-slate-500"
                        >{selectedPasswordIds.size}</span
                    >
                {:else}
                    <button
                        on:click={openAddModal}
                        class="h-9 px-3 md:px-4 bg-amber-600 hover:bg-amber-700 text-white rounded-lg text-sm font-bold shadow-md flex items-center gap-1 md:gap-2"
                    >
                        <i class="ph-bold ph-plus"></i>
                        <span class="hidden md:inline">{$_('common.new')}</span>
                    </button>
                {/if}
                <div class="relative">
                    <button
                        on:click={toggleExportMenu}
                        class="export-menu-button h-9 px-3 bg-slate-100 hover:bg-slate-200 rounded-lg text-slate-600"
                        aria-label="更多操作"
                    >
                        <i class="ph ph-dots-three-vertical"></i>
                    </button>
                    {#if showExportMenu}
                        <div
                            class="export-menu-dropdown absolute right-0 top-full mt-1 bg-white border border-slate-200 rounded-lg shadow-lg py-1 z-50 min-w-[150px] origin-top-right"
                            transition:fly={{ y: -5, duration: menuMotionDuration(), opacity: 0.4 }}
                        >
                            <button
                                on:click={toggleSelectMode}
                                class="w-full text-left px-4 py-2.5 text-sm hover:bg-slate-50 flex items-center gap-2"
                            >
                                <i
                                    class="ph ph-check-square text-lg text-blue-600"
                                ></i>
                                {selectMode ? $_('passwords.exit_select') : $_('passwords.select_export')}
                            </button>
                            <button
                                on:click={openExportModal}
                                class="w-full text-left px-4 py-2.5 text-sm hover:bg-slate-50 flex items-center gap-2"
                            >
                                <i class="ph ph-export text-lg text-green-600"></i> {$_('passwords.export_passwords')}
                            </button>
                            <button
                                on:click={triggerImport}
                                class="w-full text-left px-4 py-2.5 text-sm hover:bg-slate-50 flex items-center gap-2"
                            >
                                <i class="ph ph-download text-lg text-purple-600"></i> {$_('passwords.import_passwords')}
                            </button>
                            <button
                                on:click={openChangeMasterPasswordModal}
                                class="w-full text-left px-4 py-2.5 text-sm hover:bg-slate-50 flex items-center gap-2"
                            >
                                <i class="ph ph-password text-lg text-blue-600"></i>
                                {$_('passwords.change_master')}
                            </button>
                            <hr class="my-1 border-slate-100" />
                            {#if deviceBindingSupported}
                                <button
                                    on:click={deviceBindingEnabled
                                        ? handleDisableDeviceBinding
                                        : handleEnableDeviceBinding}
                                    class="w-full text-left px-4 py-2.5 text-sm hover:bg-slate-50 flex items-center gap-2"
                                >
                                    <i
                                        class="ph {deviceBindingEnabled
                                            ? 'ph-check-square'
                                            : 'ph-square'} text-lg text-emerald-600"
                                    ></i>
                                    {$_('passwords.device_binding')}
                                </button>
                                {#if deviceBindingEnabled}
                                    <button
                                        on:click={handleRegenerateRecoveryCode}
                                        class="w-full text-left px-4 py-2.5 text-sm hover:bg-slate-50 flex items-center gap-2"
                                    >
                                        <i class="ph ph-key text-lg text-emerald-600"></i>
                                        {$_('passwords.recovery_code_regenerate')}
                                    </button>
                                    <button
                                        on:click={pinEnabled ? handleRemovePin : openPinSetup}
                                        class="w-full text-left px-4 py-2.5 text-sm hover:bg-slate-50 flex items-center gap-2"
                                    >
                                        <i
                                            class="ph {pinEnabled
                                                ? 'ph-check-square'
                                                : 'ph-square'} text-lg text-amber-600"
                                        ></i>
                                        {pinEnabled
                                            ? $_('passwords.pin_remove')
                                            : $_('passwords.pin_set')}
                                    </button>
                                    {#if biometricSupported && pinEnabled}
                                        <button
                                            on:click={biometricEnabled
                                                ? handleRemoveBiometric
                                                : openBiometricSetup}
                                            class="w-full text-left px-4 py-2.5 text-sm hover:bg-slate-50 flex items-center gap-2"
                                        >
                                            <i
                                                class="ph {biometricEnabled
                                                    ? 'ph-check-square'
                                                    : 'ph-square'} text-lg text-cyan-600"
                                            ></i>
                                            {biometricEnabled
                                                ? $_('passwords.biometric_disable')
                                                : $_('passwords.biometric_enable')}
                                        </button>
                                    {/if}
                                {/if}
                                <hr class="my-1 border-slate-100" />
                            {/if}
                            <button
                                on:click={toggleRememberSession}
                                class="w-full text-left px-4 py-2.5 text-sm hover:bg-slate-50 flex items-center gap-2"
                            >
                                <i class="ph {$rememberSession ? 'ph-check-square' : 'ph-square'} text-lg text-indigo-600"></i>
                                {$_('passwords.remember_session')}
                            </button>
                            <button
                                on:click={lockVault}
                                class="w-full text-left px-4 py-2.5 text-sm hover:bg-slate-50 flex items-center gap-2"
                            >
                                <i class="ph ph-lock text-lg text-slate-500"></i> {$_('passwords.lock')}
                            </button>
                            <button
                                on:click={clearAllPasswords}
                                class="w-full text-left px-4 py-2.5 text-sm text-red-600 hover:bg-red-50 flex items-center gap-2"
                            >
                                <i class="ph ph-trash text-lg"></i> {$_('passwords.clear_all')}
                            </button>
                        </div>
                    {/if}
                </div>
            </div>
        {/if}
    </header>

    {#if showImportProgress}
        <div class="bg-purple-50 border-b border-purple-200 px-4 py-3">
            <div class="flex items-center justify-between mb-2">
                <span class="text-sm text-purple-700 font-bold"
                    >{$_('passwords.importing')}</span
                >
                <span class="text-xs text-purple-600"
                    >{importProgress} / {importTotal}</span
                >
            </div>
            <div class="w-full bg-purple-200 rounded-full h-2">
                <div
                    class="bg-purple-600 h-2 rounded-full transition-all duration-100"
                    style="width: {(importProgress / importTotal) * 100}%"
                ></div>
            </div>
        </div>
    {/if}

    {#if $isPasswordsUnlocked}
        <div class="flex flex-1 overflow-hidden relative">
            {#if isMobile && showSidebar}
                <div
                    class="absolute inset-0 bg-black/30 z-20"
                    on:click={() => (showSidebar = false)}
                    on:keydown={() => (showSidebar = false)}
                    role="button"
                    tabindex="0"
                ></div>
            {/if}

            <div
                id="vault-category-sidebar"
                class="w-48 md:w-56 bg-white border-r border-slate-200 flex flex-col shrink-0 absolute md:relative z-30 h-full transition-transform duration-200"
                class:translate-x-0={!isMobile || showSidebar}
                class:-translate-x-full={isMobile && !showSidebar}
            >
                <div class="p-3 border-b border-slate-100">
                    <input
                        type="text"
                        bind:value={searchQuery}
                        placeholder={$_('common.search')}
                        class="w-full bg-slate-50 border border-slate-200 rounded-lg px-3 py-2 text-sm focus:outline-none focus:border-amber-400"
                    />
                </div>
                <div bind:this={categoryListEl} class="flex-1 overflow-y-auto py-2 relative">
                    <div class="pointer-events-none absolute left-2 right-2 rounded-lg bg-amber-50 dark:bg-amber-900/20 transition-transform duration-300 ease-out"
                        style={`top:0;height:${categoryPill.height}px;transform:translate3d(0,${categoryPill.top}px,0);opacity:${categoryPill.ready ? 1 : 0}`}></div>
                    <button
                        data-category-button
                        data-active={selectedCategory === "__ALL__"}
                        on:click={() => selectCategory("__ALL__")}
                        class="relative z-10 w-full text-left px-4 py-2.5 text-sm transition"
                        class:text-amber-700={selectedCategory === "__ALL__"}
                        class:font-bold={selectedCategory === "__ALL__"}
                        class:text-slate-600={selectedCategory !== "__ALL__"}
                        class:hover:text-amber-700={selectedCategory !== "__ALL__"}
                    >
                        <i class="ph ph-folder-open mr-2"></i> {$_('common.all')}
                    </button>
                    {#each $passwordCategories as category}
                        <button
                            data-category-button
                            data-active={selectedCategory === category}
                            on:click={() => selectCategory(category)}
                            class="relative z-10 w-full flex items-center min-w-0 text-left px-4 py-2.5 text-sm transition"
                            class:text-amber-700={selectedCategory === category}
                            class:font-bold={selectedCategory === category}
                            class:text-slate-600={selectedCategory !== category}
                            class:hover:text-amber-700={selectedCategory !== category}
                        >
                            <i class="ph ph-folder mr-2 shrink-0"></i>
                            <span class="truncate" title={category}>{category}</span>
                        </button>
                    {/each}
                </div>
                <div class="p-3 border-t border-slate-100">
                    <button type="button" on:click={(event) => openCustomCategory("filter", event)}
                        class="w-full flex items-center justify-center gap-2 rounded-lg border border-dashed border-amber-300 px-3 py-2 text-sm font-bold text-amber-700 hover:bg-amber-50 transition-colors">
                        <i class="ph ph-folder-plus"></i> {$_('passwords.custom_category')}
                    </button>
                </div>
                <SidebarResizeHandle controls="vault-category-sidebar" storageKey="workplan_vault_categories_panel_width" defaultWidth={224} minWidth={180} maxWidth={400} />
            </div>

            <div
                class="flex-1 min-w-0 overflow-y-auto p-4 overscroll-contain"
                style="-webkit-overflow-scrolling: touch;"
            >
                {#if filteredPasswords.length === 0}
                    <div
                        class="flex items-center justify-center h-64 text-slate-400"
                    >
                        <div class="text-center">
                            <i class="ph ph-key text-5xl mb-4"></i>
                            <p class="text-lg font-bold">{$_('passwords.no_records')}</p>
                            {#if isMobile}
                                <button
                                    on:click={() => (showSidebar = true)}
                                    class="mt-4 text-amber-600 font-bold text-sm"
                                >
                                    <i class="ph ph-funnel"></i> {$_('passwords.filter_category')}
                                </button>
                            {/if}
                        </div>
                    </div>
                {:else}
                    <div class="password-grid pb-4">
                        {#each displayedPasswords as password, index (password.id)}
                            <div
                                class="bg-white rounded-xl border border-slate-200 p-4 shadow-sm hover:shadow-md transition flex flex-col password-card"
                                class:ring-2={selectMode &&
                                    selectedPasswordIds.has(password.id)}
                                class:ring-amber-400={selectMode &&
                                    selectedPasswordIds.has(password.id)}
                                style="animation-delay: {Math.min(
                                    index % 50,
                                    10,
                                ) * 30}ms"
                            >
                                <div
                                    class="flex items-start justify-between mb-3"
                                >
                                    <div
                                        class="flex-1 min-w-0 flex items-center gap-2"
                                    >
                                        {#if selectMode}
                                            <button
                                                on:click={() =>
                                                    togglePasswordSelection(
                                                        password.id,
                                                    )}
                                                class="shrink-0"
                                                aria-label="选择密码"
                                            >
                                                <i
                                                    class="ph {selectedPasswordIds.has(
                                                        password.id,
                                                    )
                                                        ? 'ph-check-square'
                                                        : 'ph-square'} text-2xl text-amber-600"
                                                ></i>
                                            </button>
                                        {/if}
                                        <div class="flex-1 min-w-0">
                                            <h3
                                                class="font-bold text-slate-800 text-base mb-1 truncate"
                                            >
                                                {password.title}
                                            </h3>
                                            <span
                                                class="inline-block max-w-full truncate align-middle text-xs px-2 py-1 bg-amber-100 text-amber-700 rounded"
                                                title={password.category}
                                                >{password.category}</span
                                            >
                                        </div>
                                    </div>
                                    {#if !selectMode}
                                        <div class="flex gap-1 shrink-0 ml-2">
                                            <button
                                                on:click={() =>
                                                    openEditModal(password)}
                                                class="p-2 text-slate-400 hover:text-blue-600 hover:bg-blue-50 rounded-lg"
                                                aria-label="编辑密码"
                                            >
                                                <i class="ph ph-pencil-simple"
                                                ></i>
                                            </button>
                                            <button
                                                on:click={() =>
                                                    deletePassword(password.id)}
                                                class="p-2 text-slate-400 hover:text-red-600 hover:bg-red-50 rounded-lg"
                                                aria-label="删除密码"
                                            >
                                                <i class="ph ph-trash"></i>
                                            </button>
                                        </div>
                                    {/if}
                                </div>

                                <div class="space-y-2 text-sm flex-1">
                                    <div class="flex items-center gap-2 h-7">
                                        <i
                                            class="ph ph-user text-slate-400 shrink-0"
                                        ></i>
                                        <span
                                            class="text-slate-600 truncate flex-1 {!password.username
                                                ? 'text-slate-400 italic'
                                                : ''}"
                                        >
                                            {password.username || $_('passwords.not_set')}
                                        </span>
                                        {#if password.username}
                                            <button
                                                on:click={() =>
                                                    copyToClipboard(
                                                        password.username,
                                                    )}
                                                class="text-slate-400 hover:text-blue-600 shrink-0 p-1"
                                                aria-label="复制账号"
                                            >
                                                <i class="ph ph-copy"></i>
                                            </button>
                                        {/if}
                                    </div>

                                    <div class="flex items-center gap-2 h-7">
                                        <i
                                            class="ph ph-lock text-slate-400 shrink-0"
                                        ></i>
                                        <input
                                            type={showPasswordValue[password.id]
                                                ? "text"
                                                : "password"}
                                            value={showPasswordValue[
                                                password.id
                                            ]
                                                ? decryptedCache[password.id] ||
                                                  "••••••••"
                                                : "••••••••"}
                                            readonly
                                            class="flex-1 bg-slate-50 px-2 py-1 rounded text-slate-600 font-mono text-xs min-w-0"
                                        />
                                        <button
                                            on:click={() =>
                                                togglePasswordVisibility(
                                                    password.id,
                                                    password.password,
                                                )}
                                            class="text-slate-400 hover:text-blue-600 shrink-0 p-1"
                                            aria-label={showPasswordValue[password.id] ? "隐藏密码" : "显示密码"}
                                        >
                                            <i
                                                class="ph ph-eye{showPasswordValue[
                                                    password.id
                                                ]
                                                    ? '-slash'
                                                    : ''}"
                                            ></i>
                                        </button>
                                        <button
                                            on:click={() =>
                                                copyPassword(
                                                    password.id,
                                                    password.password,
                                                )}
                                            class="text-slate-400 hover:text-blue-600 shrink-0 p-1"
                                            aria-label="复制密码"
                                        >
                                            <i class="ph ph-copy"></i>
                                        </button>
                                    </div>

                                    {#if password.url}
                                        <div
                                            class="flex items-center gap-2 h-7"
                                        >
                                            <i
                                                class="ph ph-link text-slate-400 shrink-0"
                                            ></i>
                                            <a
                                                href={password.url}
                                                target="_blank"
                                                rel="noopener noreferrer"
                                                class="text-blue-600 hover:underline truncate flex-1 text-xs"
                                            >
                                                {password.url}
                                            </a>
                                        </div>
                                    {/if}

                                    {#if password.notes}
                                        <div class="flex items-start gap-2">
                                            <i
                                                class="ph ph-note text-slate-400 mt-0.5 shrink-0"
                                            ></i>
                                            <span
                                                class="text-slate-500 text-xs line-clamp-2"
                                                >{password.notes}</span
                                            >
                                        </div>
                                    {/if}
                                </div>
                            </div>
                        {/each}
                    </div>

                    {#if filteredPasswords.length > 50}
                        <div class="flex items-center justify-center gap-4 py-6 pb-20">
                            <button disabled={displayCount <= 50} on:click={() => displayCount -= 50}
                                class="px-4 py-2 rounded-lg bg-slate-100 disabled:opacity-40">{$_('passwords.previous_page')}</button>
                            <span class="text-sm text-slate-500">{Math.ceil(displayCount / 50)} / {Math.ceil(filteredPasswords.length / 50)}</span>
                            <button disabled={!hasMore} on:click={nextPasswordPage}
                                class="px-4 py-2 rounded-lg bg-slate-100 disabled:opacity-40">{$_('passwords.next_page')}</button>
                        </div>
                    {:else}
                        <div class="pb-20"></div>
                    {/if}
                {/if}
            </div>
        </div>
    {/if}
</div>

<AnimatedModal show={showImportPasswordModal} onClose={() => (showImportPasswordModal = false)} zIndex={50} panelClass="max-w-md password-panel p-5 md:p-6 max-h-[92vh] overflow-y-auto">

            <h3
                class="text-xl font-bold text-slate-800 mb-4 flex items-center gap-2"
            >
                <i class="ph-fill ph-lock text-purple-600"></i> {$_('passwords.import_password_title')}
            </h3>
            <p class="text-sm text-slate-600 mb-4">
                {$_('passwords.import_password_desc')}
            </p>
            <input
                type="password"
                bind:value={importPasswordInput}
                on:keydown={(e) => e.key === "Enter" && verifyImportPassword()}
                placeholder={$_('passwords.import_password_placeholder')}
                class="w-full border border-slate-200 rounded-lg px-3 py-2.5 mb-3 focus:outline-none focus:border-purple-400"
            />
            <p class="text-xs text-slate-500 mb-4">
                {$_('passwords.remaining_attempts', { values: { remaining: 3 - importAttempts } })}
            </p>
            <div class="flex gap-3">
                <button
                    on:click={cancelImportPassword}
                    class="flex-1 py-2.5 bg-slate-100 text-slate-600 rounded-lg font-bold hover:bg-slate-200"
                >
                    {$_('common.cancel')}
                </button>
                <button
                    on:click={verifyImportPassword}
                    class="flex-1 py-2.5 bg-purple-600 text-white rounded-lg font-bold hover:bg-purple-700"
                >
                    {$_('passwords.decrypt_import')}
                </button>
            </div>
</AnimatedModal>


<ImportConflictModal
    show={showConflictModal}
    items={conflictItems}
    summary={pendingClassification?.summary}
    onConfirm={finishImport}
    onCancel={cancelConflictImport}
/>

{#if canUndoImport && !showImportProgress}
    <div class="fixed bottom-4 left-1/2 -translate-x-1/2 z-40 flex items-center gap-3 bg-slate-800 text-white text-sm px-4 py-2 rounded-lg shadow-lg">
        <span>{$_('passwords.import_undo_hint')}</span>
        <button class="font-bold text-purple-300 hover:text-purple-200" on:click={undoImport}>{$_('passwords.import_undo')}</button>
        <button class="text-slate-400 hover:text-white" on:click={() => (canUndoImport = false)} aria-label="close"><i class="ph ph-x"></i></button>
    </div>
{/if}

<AnimatedModal show={showExportModal} onClose={() => (showExportModal = false)} zIndex={50} panelClass="max-w-md password-panel p-5 md:p-6 max-h-[92vh] overflow-y-auto">

            <h3
                class="text-xl font-bold text-slate-800 mb-4 flex items-center gap-2"
            >
                <i class="ph-fill ph-export text-amber-600"></i> {$_('passwords.export_title')}
            </h3>
            <p class="text-sm text-slate-600 mb-4">
                {selectMode && selectedPasswordIds.size > 0
                    ? $_('passwords.export_selected_count', { values: { count: selectedPasswordIds.size } })
                    : $_('passwords.export_all_count', { values: { count: $passwordsList.length } })}
            </p>
            <div class="space-y-3 mb-6">
                <button
                    on:click={() => handleExport("csv", false)}
                    class="w-full flex items-center gap-3 p-4 bg-slate-50 hover:bg-slate-100 rounded-lg border border-slate-200 transition"
                >
                    <i class="ph ph-file-csv text-2xl text-green-600"></i>
                    <div class="flex-1 text-left">
                        <div class="font-bold text-slate-700">{$_('passwords.csv_format')}</div>
                        <div class="text-xs text-slate-500">
                            {$_('passwords.csv_desc')}
                        </div>
                    </div>
                </button>
                <button
                    on:click={() => handleExport("json", true)}
                    class="w-full flex items-center gap-3 p-4 bg-amber-50 hover:bg-amber-100 rounded-lg border border-amber-200 transition"
                >
                    <i class="ph ph-lock text-2xl text-amber-600"></i>
                    <div class="flex-1 text-left">
                        <div class="font-bold text-slate-700">{$_('passwords.encrypted_json')}</div>
                        <div class="text-xs text-slate-500">{$_('passwords.encrypted_json_desc')}</div>
                    </div>
                </button>
            </div>
            <button
                on:click={() => (showExportModal = false)}
                class="w-full py-2.5 bg-slate-100 text-slate-600 rounded-lg font-bold hover:bg-slate-200"
            >
                {$_('common.cancel')}
            </button>
</AnimatedModal>


<AnimatedModal show={showSetupModal} onClose={() => (showSetupModal = false)} zIndex={50} panelClass="max-w-md password-panel p-5 md:p-6 max-h-[92vh] overflow-y-auto">

            <h3
                class="text-xl font-bold text-slate-800 mb-4 flex items-center gap-2"
            >
                <i class="ph-fill ph-lock-key text-amber-600"></i> {$_('passwords.setup_title')}
            </h3>
            <p class="text-sm text-slate-600 mb-4">
                {$_('passwords.setup_desc')}
            </p>
            <div class="space-y-3">
                <div>
                    <label
                        for="password-master-password"
                        class="text-xs font-bold text-slate-500 uppercase mb-1 block"
                        >{$_('passwords.master_label')}</label
                    >
                    <input
                        id="password-master-password"
                        type="password"
                        bind:value={masterPassword}
                        placeholder={$_('passwords.master_placeholder')}
                        class="w-full border border-slate-200 rounded-lg px-3 py-2.5 focus:outline-none focus:border-amber-400"
                    />
                </div>
                <div>
                    <label
                        for="password-master-password-confirm"
                        class="text-xs font-bold text-slate-500 uppercase mb-1 block"
                        >{$_('passwords.confirm_label')}</label
                    >
                    <input
                        id="password-master-password-confirm"
                        type="password"
                        bind:value={confirmPassword}
                        placeholder={$_('passwords.confirm_placeholder')}
                        on:keydown={(e) =>
                            e.key === "Enter" && setupMasterPassword()}
                        class="w-full border border-slate-200 rounded-lg px-3 py-2.5 focus:outline-none focus:border-amber-400"
                    />
                </div>
            </div>
            <button
                on:click={setupMasterPassword}
                class="w-full mt-4 py-3 bg-amber-600 text-white rounded-lg font-bold hover:bg-amber-700"
            >
                {$_('passwords.create_master')}
            </button>
</AnimatedModal>


<AnimatedModal show={showUnlockModal} onClose={() => (showUnlockModal = false)} zIndex={50} panelClass="max-w-md password-panel p-5 md:p-6 max-h-[92vh] overflow-y-auto">

            <div class="mb-5 flex items-start gap-3">
                <div class="flex h-11 w-11 shrink-0 items-center justify-center rounded-2xl bg-gradient-to-br from-amber-400 to-orange-500 text-white shadow-lg shadow-amber-500/20">
                    <i class="ph-fill ph-lock-key text-xl"></i>
                </div>
                <div class="min-w-0 flex-1">
                    <h3 class="text-lg font-black tracking-tight text-slate-800 dark:text-slate-100">
                        {$_('passwords.unlock_title')}
                    </h3>
                    <p class="mt-1 text-xs text-slate-500 dark:text-slate-400">
                        {$_('passwords.subtitle')}
                    </p>
                </div>
                <button on:click={() => (showUnlockModal = false)} aria-label={$_('common.close')}
                    class="rounded-lg p-1.5 text-slate-400 transition-colors hover:bg-slate-100 hover:text-slate-600 dark:hover:bg-slate-800 dark:hover:text-slate-200">
                    <i class="ph ph-x text-lg"></i>
                </button>
            </div>
            {#if unlockMode === "pin" && pinEnabled}
                <div class="space-y-3">
                    <div>
                        <label
                            for="password-unlock-pin"
                            class="text-xs font-bold text-slate-500 uppercase mb-1 block"
                            >{$_('passwords.pin_title')}</label
                        >
                        <input
                            id="password-unlock-pin"
                            type="password"
                            inputmode="numeric"
                            autocomplete="off"
                            maxlength="12"
                            bind:value={unlockPin}
                            on:keydown={(e) => e.key === "Enter" && unlockWithPin()}
                            placeholder={$_('passwords.pin_placeholder')}
                            class="w-full border border-slate-200 rounded-lg px-3 py-2.5 tracking-[0.4em] text-center focus:outline-none focus:border-amber-400"
                        />
                        {#if pinError}
                            <p class="text-xs text-red-600 mt-1.5 font-medium">{pinError}</p>
                        {/if}
                    </div>
                </div>
                <button
                    on:click={unlockWithPin}
                    class="w-full mt-4 py-3 bg-amber-600 text-white rounded-lg font-bold hover:bg-amber-700"
                >
                    {$_('passwords.pin_unlock')}
                </button>
                {#if biometricEnabled}
                    <button
                        on:click={handleBiometricUnlock}
                        disabled={biometricBusy}
                        class="w-full mt-3 py-2.5 border border-amber-200 text-amber-700 rounded-lg font-bold text-sm hover:bg-amber-50 disabled:opacity-60 flex items-center justify-center gap-2"
                    >
                        <i class="ph {biometricBusy ? 'ph-spinner animate-spin' : 'ph-fingerprint'} text-lg"></i>
                        {$_('passwords.biometric_unlock')}
                    </button>
                    {#if biometricError}
                        <p class="text-xs text-red-600 mt-1.5 font-medium text-center">{biometricError}</p>
                    {/if}
                {/if}
                <button
                    on:click={switchToPasswordUnlock}
                    class="w-full mt-3 py-2 text-slate-500 hover:text-amber-700 text-sm font-bold"
                >
                    {$_('passwords.use_master_instead')}
                </button>
            {:else}
                <div class="space-y-3">
                    <div>
                        <label
                            for="password-unlock-input"
                            class="text-xs font-bold text-slate-500 uppercase mb-1 block"
                            >{$_('passwords.label_password')}</label
                        >
                        <input
                            id="password-unlock-input"
                            type="password"
                            bind:this={unlockPasswordInput}
                            bind:value={unlockPassword}
                            on:keydown={(e) => e.key === "Enter" && unlockVault()}
                            placeholder={$_('passwords.master_placeholder')}
                            class="w-full border border-slate-200 rounded-lg px-3 py-2.5 focus:outline-none focus:border-amber-400"
                        />
                    </div>
                </div>
                <button
                    disabled={unlockBusy}
                    on:click={unlockVault}
                    class="w-full mt-4 py-3 bg-amber-600 text-white rounded-lg font-bold hover:bg-amber-700"
                >
                    {unlockBusy ? $_('common.loading') : $_('passwords.unlock')}
                </button>
                {#if unlockError}<p role="alert" class="mt-2 text-sm text-red-600">{unlockError}</p>{/if}
                {#if pinEnabled}
                    <button
                        on:click={() => { unlockMode = "pin"; pinError = ""; }}
                        class="w-full mt-3 py-2 text-slate-500 hover:text-amber-700 text-sm font-bold"
                    >
                        {$_('passwords.pin_unlock')}
                    </button>
                {/if}
                {#if deviceBindingEnabled}
                    <button
                        on:click={() => (showRecoverModal = true)}
                        class="w-full mt-2 py-2 text-slate-500 hover:text-amber-700 text-sm font-bold"
                    >
                        {$_('passwords.recover_title')}
                    </button>
                {/if}
                <button
                    on:click={handleForgotPassword}
                    class="w-full mt-3 py-2 text-slate-500 hover:text-red-600 text-sm font-bold"
                >
                    {$_('passwords.forgot_password')}
                </button>
            {/if}
</AnimatedModal>


<AnimatedModal show={showRecoveryCodeModal} onClose={() => (showRecoveryCodeModal = false)} zIndex={60} panelClass="max-w-md password-panel p-5 md:p-6 max-h-[92vh] overflow-y-auto">

            <h3 class="text-xl font-bold text-slate-800 mb-2 flex items-center gap-2">
                <i class="ph-fill ph-key text-emerald-600"></i>
                {$_('passwords.recovery_code_title')}
            </h3>
            <p class="text-sm text-slate-600 mb-4">
                {$_('passwords.recovery_code_desc')}
            </p>
            <div
                class="bg-slate-50 border-2 border-dashed border-emerald-300 rounded-lg p-4 text-center"
            >
                <code class="text-lg font-bold tracking-wider text-slate-800 break-all">
                    {recoveryCodeToShow}
                </code>
            </div>
            <button
                on:click={copyRecoveryCode}
                class="w-full mt-3 py-2.5 border border-slate-200 rounded-lg text-sm font-bold text-slate-600 hover:bg-slate-50 flex items-center justify-center gap-2"
            >
                <i class="ph ph-copy"></i>
                {$_('common.copy')}
            </button>
            <button
                on:click={() => {
                    showRecoveryCodeModal = false;
                    recoveryCodeToShow = "";
                }}
                class="w-full mt-3 py-3 bg-emerald-600 text-white rounded-lg font-bold hover:bg-emerald-700"
            >
                {$_('passwords.recovery_code_saved')}
            </button>
</AnimatedModal>


<AnimatedModal show={showPinSetupModal} onClose={() => (showPinSetupModal = false)} zIndex={60} panelClass="max-w-md password-panel p-5 md:p-6 max-h-[92vh] overflow-y-auto">

            <h3 class="text-xl font-bold text-slate-800 mb-2 flex items-center gap-2">
                <i class="ph-fill ph-number-square-four text-amber-600"></i>
                {$_('passwords.pin_set')}
            </h3>
            <p class="text-sm text-slate-600 mb-4">{$_('passwords.pin_desc')}</p>
            <div class="space-y-3">
                <input
                    type="password"
                    inputmode="numeric"
                    autocomplete="off"
                    maxlength="12"
                    bind:value={newPin}
                    placeholder={$_('passwords.pin_placeholder')}
                    class="w-full border border-slate-200 rounded-lg px-3 py-2.5 tracking-[0.3em] text-center focus:outline-none focus:border-amber-400"
                />
                <input
                    type="password"
                    inputmode="numeric"
                    autocomplete="off"
                    maxlength="12"
                    bind:value={confirmPin}
                    on:keydown={(e) => e.key === "Enter" && handleSetPin()}
                    placeholder={$_('passwords.pin_confirm_placeholder')}
                    class="w-full border border-slate-200 rounded-lg px-3 py-2.5 tracking-[0.3em] text-center focus:outline-none focus:border-amber-400"
                />
            </div>
            <div class="flex gap-2 mt-4">
                <button
                    on:click={() => (showPinSetupModal = false)}
                    class="flex-1 py-2.5 border border-slate-200 rounded-lg font-bold text-slate-600 hover:bg-slate-50"
                >
                    {$_('common.cancel')}
                </button>
                <button
                    on:click={handleSetPin}
                    class="flex-1 py-2.5 bg-amber-600 text-white rounded-lg font-bold hover:bg-amber-700"
                >
                    {$_('common.confirm')}
                </button>
            </div>
</AnimatedModal>


<AnimatedModal show={showBiometricSetupModal} onClose={() => (showBiometricSetupModal = false)} zIndex={60} panelClass="max-w-md password-panel p-5 md:p-6 max-h-[92vh] overflow-y-auto">

            <h3 class="text-xl font-bold text-slate-800 mb-2 flex items-center gap-2">
                <i class="ph-fill ph-fingerprint text-teal-600"></i>
                {$_('passwords.biometric_title')}
            </h3>
            <p class="text-sm text-slate-600 mb-4">{$_('passwords.biometric_desc')}</p>
            <div class="space-y-3">
                <label
                    for="password-biometric-pin"
                    class="text-xs font-bold text-slate-500 uppercase block"
                    >{$_('passwords.biometric_confirm_pin')}</label
                >
                <input
                    id="password-biometric-pin"
                    type="password"
                    inputmode="numeric"
                    autocomplete="off"
                    maxlength="12"
                    bind:value={biometricSetupPin}
                    on:keydown={(e) => e.key === "Enter" && handleEnableBiometric()}
                    placeholder={$_('passwords.pin_placeholder')}
                    class="w-full border border-slate-200 rounded-lg px-3 py-2.5 tracking-[0.3em] text-center focus:outline-none focus:border-teal-400"
                />
            </div>
            <div class="flex gap-2 mt-4">
                <button
                    on:click={() => (showBiometricSetupModal = false)}
                    class="flex-1 py-2.5 border border-slate-200 rounded-lg font-bold text-slate-600 hover:bg-slate-50"
                >
                    {$_('common.cancel')}
                </button>
                <button
                    on:click={handleEnableBiometric}
                    class="flex-1 py-2.5 bg-teal-600 text-white rounded-lg font-bold hover:bg-teal-700"
                >
                    {$_('common.confirm')}
                </button>
            </div>
</AnimatedModal>


<AnimatedModal show={showRecoverModal} onClose={() => (showRecoverModal = false)} zIndex={60} panelClass="max-w-md password-panel p-5 md:p-6 max-h-[92vh] overflow-y-auto">

            <h3 class="text-xl font-bold text-slate-800 mb-2 flex items-center gap-2">
                <i class="ph-fill ph-lifebuoy text-emerald-600"></i>
                {$_('passwords.recover_title')}
            </h3>
            <p class="text-sm text-slate-600 mb-4">{$_('passwords.recover_desc')}</p>
            <div class="space-y-3">
                <input
                    type="text"
                    bind:value={recoverCode}
                    placeholder={$_('passwords.recover_placeholder')}
                    class="w-full border border-slate-200 rounded-lg px-3 py-2.5 font-mono uppercase focus:outline-none focus:border-emerald-400"
                />
                <input
                    type="password"
                    bind:value={recoverMasterPassword}
                    on:keydown={(e) => e.key === "Enter" && handleRecoverWithCode()}
                    placeholder={$_('passwords.master_placeholder')}
                    class="w-full border border-slate-200 rounded-lg px-3 py-2.5 focus:outline-none focus:border-emerald-400"
                />
            </div>
            <div class="flex gap-2 mt-4">
                <button
                    on:click={() => (showRecoverModal = false)}
                    class="flex-1 py-2.5 border border-slate-200 rounded-lg font-bold text-slate-600 hover:bg-slate-50"
                >
                    {$_('common.cancel')}
                </button>
                <button
                    on:click={handleRecoverWithCode}
                    class="flex-1 py-2.5 bg-emerald-600 text-white rounded-lg font-bold hover:bg-emerald-700"
                >
                    {$_('passwords.recover_btn')}
                </button>
            </div>
</AnimatedModal>


<AnimatedModal show={showAddModal} dismissible={!showCustomCategoryModal} onClose={() => (showAddModal = false)} zIndex={50} panelClass="max-w-lg password-panel p-5 md:p-6 max-h-[92vh] overflow-y-auto">

            <h3 class="text-xl font-bold text-slate-800 mb-4">{$_('passwords.new_title')}</h3>
            <div class="space-y-3">
                <div>
                    <label
                        for="password-new-title"
                        class="text-xs font-bold text-slate-500 uppercase mb-1 block"
                        >{$_('passwords.label_title')} {$_('passwords.required_mark')}</label
                    >
                    <input
                        id="password-new-title"
                        type="text"
                        bind:value={newPassword.title}
                        placeholder={$_('passwords.title_placeholder')}
                        class="w-full border border-slate-200 rounded-lg px-3 py-2 focus:outline-none focus:border-amber-400"
                    />
                </div>
                <div>
                    <label
                        for="password-new-username"
                        class="text-xs font-bold text-slate-500 uppercase mb-1 block"
                        >{$_('passwords.label_username')}</label
                    >
                    <input
                        id="password-new-username"
                        type="text"
                        bind:value={newPassword.username}
                        placeholder="username@example.com"
                        class="w-full border border-slate-200 rounded-lg px-3 py-2 focus:outline-none focus:border-amber-400"
                    />
                </div>
                <div>
                    <label
                        class="text-xs font-bold text-slate-500 uppercase mb-1 block flex justify-between items-center"
                    >
                        <span>{$_('passwords.label_password')} {$_('passwords.required_mark')}</span>
                        <button
                            on:click={() => generateNewPassword("new")}
                            class="text-blue-600 text-xs font-bold"
                        >
                            <i class="ph ph-magic-wand"></i> {$_('common.generate')}
                        </button>
                    </label>
                    <div class="relative">
                        <input
                            id="password-new-password"
                            type={showNewPassword ? 'text' : 'password'}
                            bind:value={newPassword.password}
                            placeholder={$_('passwords.password_placeholder')}
                            autocomplete="new-password"
                            spellcheck="false"
                            class="w-full border border-slate-200 rounded-lg px-3 py-2 pr-11 focus:outline-none focus:border-amber-400 font-mono"
                        />
                        <button type="button" on:click={() => (showNewPassword = !showNewPassword)}
                            class="absolute right-2.5 top-1/2 -translate-y-1/2 rounded-md p-1.5 text-slate-400 transition-colors hover:text-amber-500"
                            aria-label={showNewPassword ? $_('passwords.hide_password') : $_('passwords.show_password')}>
                            <i class={showNewPassword ? 'ph ph-eye-slash' : 'ph ph-eye'}></i>
                        </button>
                    </div>
                </div>
                <div>
                    <label
                        for="password-new-url"
                        class="text-xs font-bold text-slate-500 uppercase mb-1 block"
                        >{$_('passwords.label_url')}</label
                    >
                    <input
                        id="password-new-url"
                        type="url"
                        bind:value={newPassword.url}
                        placeholder="https://example.com"
                        class="w-full border border-slate-200 rounded-lg px-3 py-2 focus:outline-none focus:border-amber-400"
                    />
                </div>
                <div>
                    <div class="flex items-center justify-between gap-2 mb-1">
                        <label for="password-new-category" class="text-xs font-bold text-slate-500 uppercase">
                            {$_('passwords.label_category')}
                        </label>
                        <button type="button" on:click={(event) => openCustomCategory("new", event)}
                            class="text-xs font-bold text-amber-700 hover:text-amber-800">
                            <i class="ph ph-plus"></i> {$_('passwords.custom_category')}
                        </button>
                    </div>
                    <SelectMenu bind:value={newPassword.category} options={categoryOptions}
                        className="w-full" />
                </div>
                <div>
                    <label
                        for="password-new-notes"
                        class="text-xs font-bold text-slate-500 uppercase mb-1 block"
                        >{$_('passwords.label_notes')}</label
                    >
                    <textarea
                        id="password-new-notes"
                        bind:value={newPassword.notes}
                        rows="3"
                        placeholder={$_('passwords.notes_placeholder')}
                        class="w-full border border-slate-200 rounded-lg px-3 py-2 focus:outline-none focus:border-amber-400 resize-none"
                    ></textarea>
                </div>
            </div>
            <div class="flex gap-3 mt-4">
                <button
                    on:click={() => (showAddModal = false)}
                    class="flex-1 py-2.5 bg-slate-100 text-slate-600 rounded-lg font-bold hover:bg-slate-200"
                >
                    {$_('common.cancel')}
                </button>
                <button
                    on:click={addPassword}
                    class="flex-1 py-2.5 bg-amber-600 text-white rounded-lg font-bold hover:bg-amber-700"
                >
                    {$_('common.save')}
                </button>
            </div>
</AnimatedModal>

<AnimatedModal show={showEditModal && !!editingPassword} dismissible={!showCustomCategoryModal} onClose={() => (showEditModal = false)} zIndex={50} panelClass="max-w-lg password-panel p-5 md:p-6 max-h-[92vh] overflow-y-auto">
        {#if editingPassword}
            <h3 class="text-xl font-bold text-slate-800 mb-4">{$_('passwords.edit_title')}</h3>
            <div class="space-y-3">
                <div>
                    <label
                        for="password-edit-title"
                        class="text-xs font-bold text-slate-500 uppercase mb-1 block"
                        >{$_('passwords.label_title')} {$_('passwords.required_mark')}</label
                    >
                    <input
                        id="password-edit-title"
                        type="text"
                        bind:value={editingPassword.title}
                        class="w-full border border-slate-200 rounded-lg px-3 py-2 focus:outline-none focus:border-amber-400"
                    />
                </div>
                <div>
                    <label
                        for="password-edit-username"
                        class="text-xs font-bold text-slate-500 uppercase mb-1 block"
                        >{$_('passwords.label_username')}</label
                    >
                    <input
                        id="password-edit-username"
                        type="text"
                        bind:value={editingPassword.username}
                        class="w-full border border-slate-200 rounded-lg px-3 py-2 focus:outline-none focus:border-amber-400"
                    />
                </div>
                <div>
                    <label
                        class="text-xs font-bold text-slate-500 uppercase mb-1 block flex justify-between items-center"
                    >
                        <span>{$_('passwords.label_password')} {$_('passwords.required_mark')}</span>
                        <button
                            on:click={() => generateNewPassword("edit")}
                            class="text-blue-600 text-xs font-bold"
                        >
                            <i class="ph ph-magic-wand"></i> {$_('common.generate')}
                        </button>
                    </label>
                    <div class="relative">
                        <input
                            type={showEditPassword ? 'text' : 'password'}
                            bind:value={editingPassword.password}
                            autocomplete="new-password"
                            spellcheck="false"
                            class="w-full border border-slate-200 rounded-lg px-3 py-2 pr-11 focus:outline-none focus:border-amber-400 font-mono"
                        />
                        <button type="button" on:click={() => (showEditPassword = !showEditPassword)}
                            class="absolute right-2.5 top-1/2 -translate-y-1/2 rounded-md p-1.5 text-slate-400 transition-colors hover:text-amber-500"
                            aria-label={showEditPassword ? $_('passwords.hide_password') : $_('passwords.show_password')}>
                            <i class={showEditPassword ? 'ph ph-eye-slash' : 'ph ph-eye'}></i>
                        </button>
                    </div>
                </div>
                <div>
                    <label
                        for="password-edit-url"
                        class="text-xs font-bold text-slate-500 uppercase mb-1 block"
                        >{$_('passwords.label_url')}</label
                    >
                    <input
                        id="password-edit-url"
                        type="url"
                        bind:value={editingPassword.url}
                        class="w-full border border-slate-200 rounded-lg px-3 py-2 focus:outline-none focus:border-amber-400"
                    />
                </div>
                <div>
                    <div class="flex items-center justify-between gap-2 mb-1">
                        <label for="password-edit-category" class="text-xs font-bold text-slate-500 uppercase">
                            {$_('passwords.label_category')}
                        </label>
                        <button type="button" on:click={(event) => openCustomCategory("edit", event)}
                            class="text-xs font-bold text-amber-700 hover:text-amber-800">
                            <i class="ph ph-plus"></i> {$_('passwords.custom_category')}
                        </button>
                    </div>
                    <SelectMenu bind:value={editingPassword.category} options={categoryOptions}
                        className="w-full" />
                </div>
                <div>
                    <label
                        for="password-edit-notes"
                        class="text-xs font-bold text-slate-500 uppercase mb-1 block"
                        >{$_('passwords.label_notes')}</label
                    >
                    <textarea
                        id="password-edit-notes"
                        bind:value={editingPassword.notes}
                        rows="3"
                        class="w-full border border-slate-200 rounded-lg px-3 py-2 focus:outline-none focus:border-amber-400 resize-none"
                    ></textarea>
                </div>
            </div>
            <div class="flex gap-3 mt-4">
                <button
                    on:click={() => {
                        showEditModal = false;
                        editingPassword = null;
                    }}
                    class="flex-1 py-2.5 bg-slate-100 text-slate-600 rounded-lg font-bold hover:bg-slate-200"
                >
                    {$_('common.cancel')}
                </button>
                <button
                    on:click={updatePassword}
                    class="flex-1 py-2.5 bg-amber-600 text-white rounded-lg font-bold hover:bg-amber-700"
                >
                    {$_('common.save')}
                </button>
            </div>
        {/if}
</AnimatedModal>

<AnimatedModal show={showChangeMasterPasswordModal} dismissible={!changingMaster} closeOnBackdrop={!changingMaster} onClose={() => (showChangeMasterPasswordModal = false)} zIndex={60} panelClass="max-w-md password-panel p-5 md:p-6 max-h-[92vh] overflow-y-auto">

            <h3
                class="text-xl font-bold text-slate-800 mb-4 flex items-center gap-2"
            >
                <i class="ph-fill ph-password text-blue-600"></i> {$_('passwords.change_master_title')}
            </h3>
            <div class="space-y-3">
                <div>
                    <label
                        for="password-old-master"
                        class="text-xs font-bold text-slate-500 uppercase mb-1 block"
                        >{$_('passwords.old_password_label')}</label
                    >
                    <input
                        id="password-old-master"
                        type="password"
                        bind:value={oldMasterPassword}
                        on:keydown={(e) => e.key === "Enter" && handleChangeMasterPassword()}
                        placeholder={$_('passwords.old_password_placeholder')}
                        class="w-full border border-slate-200 rounded-lg px-3 py-2.5 focus:outline-none focus:border-blue-400"
                    />
                </div>
                <div>
                    <label
                        for="password-new-master"
                        class="text-xs font-bold text-slate-500 uppercase mb-1 block"
                        >{$_('passwords.new_password_label')}</label
                    >
                    <input
                        id="password-new-master"
                        type="password"
                        bind:value={newMasterPassword}
                        placeholder={$_('passwords.new_password_placeholder')}
                        class="w-full border border-slate-200 rounded-lg px-3 py-2.5 focus:outline-none focus:border-blue-400"
                    />
                </div>
                <div>
                    <label
                        for="password-confirm-master"
                        class="text-xs font-bold text-slate-500 uppercase mb-1 block"
                        >{$_('passwords.confirm_new_label')}</label
                    >
                    <input
                        id="password-confirm-master"
                        type="password"
                        bind:value={confirmNewMasterPassword}
                        on:keydown={(e) =>
                            e.key === "Enter" && handleChangeMasterPassword()}
                        placeholder={$_('passwords.confirm_new_placeholder')}
                        class="w-full border border-slate-200 rounded-lg px-3 py-2.5 focus:outline-none focus:border-blue-400"
                    />
                </div>
            </div>
            <div class="flex gap-3 mt-4">
                <button
                    disabled={changingMaster}
                    on:click|stopPropagation={() => (showChangeMasterPasswordModal = false)}
                    class="px-4 py-2.5 bg-slate-100 text-slate-600 rounded-lg font-bold hover:bg-slate-200"
                >
                    {$_('common.back')}
                </button>
                <button
                    disabled={changingMaster}
                    on:click={handleChangeMasterPassword}
                    class="flex-1 py-2.5 bg-blue-600 text-white rounded-lg font-bold hover:bg-blue-700"
                >
                    {$_('passwords.confirm_change')}
                </button>
            </div>
</AnimatedModal>

<AnimatedModal show={showCustomCategoryModal} onClose={() => (showCustomCategoryModal = false)} zIndex={65}
    origin={customCategoryOrigin} animationEasing="linear" durationScale={0.6}
    ariaLabel={$_('passwords.custom_category')} panelClass="max-w-sm password-panel p-5 md:p-6">
    <h3 class="text-xl font-bold mb-2">{$_('passwords.custom_category')}</h3>
    <p id="password-category-hint" class="text-sm text-slate-500 mb-4">{$_('passwords.custom_category_hint')}</p>
    <label for="password-custom-category" class="block text-xs font-bold text-slate-500 mb-2">{$_('passwords.category_name')}</label>
    <input id="password-custom-category" bind:this={customCategoryInput} type="text" bind:value={customCategoryName}
        maxlength={MAX_PASSWORD_CATEGORY_LENGTH * 2} aria-describedby="password-category-hint password-category-error"
        aria-invalid={!!customCategoryError} autocomplete="off" placeholder={$_('passwords.custom_category_placeholder')}
        on:input={() => (customCategoryError = "")}
        on:keydown={(event) => { if (event.key === "Enter" && !event.isComposing) { event.preventDefault(); addCustomCategory(); } }} />
    <p id="password-category-error" class="text-sm text-red-600 min-h-5 mt-2" aria-live="polite">{customCategoryError}</p>
    <div class="flex gap-3 mt-4">
        <button type="button" on:click={() => (showCustomCategoryModal = false)}
            class="flex-1 py-2.5 bg-slate-100 text-slate-600 rounded-lg font-bold hover:bg-slate-200">{$_('common.cancel')}</button>
        <button type="button" on:click={addCustomCategory}
            class="flex-1 py-2.5 bg-amber-600 text-white rounded-lg font-bold hover:bg-amber-700">{$_('common.add')}</button>
    </div>
</AnimatedModal>



<style>
    :global(.password-panel) {
        background: #ffffff;
        color: #1e293b;
    }

    :global(.password-panel h3) {
        letter-spacing: -0.015em;
    }

    :global(.password-panel input:not([type="checkbox"]):not([type="radio"])),
    :global(.password-panel textarea) {
        width: 100%;
        border: 1px solid #e2e8f0;
        border-radius: 12px;
        background: #f8fafc;
        padding: 0.68rem 0.85rem;
        font-size: 0.875rem;
        color: #0f172a;
        outline: none;
        transition: border-color 160ms ease, box-shadow 160ms ease, background 160ms ease;
    }

    :global(.password-panel input:not([type="checkbox"]):not([type="radio"]):hover),
    :global(.password-panel textarea:hover) {
        border-color: #cbd5e1;
    }

    :global(.password-panel input:not([type="checkbox"]):not([type="radio"]):focus),
    :global(.password-panel textarea:focus) {
        border-color: #f59e0b;
        background: #ffffff;
        box-shadow: 0 0 0 4px rgba(245, 158, 11, 0.12);
    }

    :global(.password-panel input::placeholder),
    :global(.password-panel textarea::placeholder) {
        color: #94a3b8;
    }

    :global(.dark .password-panel) {
        background: #0f172a !important;
        color: #e2e8f0;
    }

    :global(.dark .password-panel h3) {
        color: #f1f5f9;
    }

    :global(.dark .password-panel p),
    :global(.dark .password-panel label),
    :global(.dark .password-panel .text-slate-500),
    :global(.dark .password-panel .text-slate-600) {
        color: #94a3b8;
    }

    :global(.dark .password-panel input:not([type="checkbox"]):not([type="radio"])),
    :global(.dark .password-panel textarea) {
        background: #0b1220;
        border-color: #475569;
        color: #f8fafc;
    }

    :global(.dark .password-panel input:not([type="checkbox"]):not([type="radio"]):focus),
    :global(.dark .password-panel textarea:focus) {
        border-color: #fbbf24;
        background: #0b1220;
        box-shadow: 0 0 0 4px rgba(251, 191, 36, 0.14);
    }

    :global(.dark .password-panel .bg-slate-100) {
        background: #1e293b;
    }

    :global(.dark .password-panel .text-slate-600) {
        color: #cbd5e1;
    }

    .password-grid {
        display: grid;
        grid-template-columns: minmax(0, 1fr);
        gap: 0.75rem;
        align-items: stretch;
    }

    .password-card {
        min-width: 0;
        animation: password-card-in 0.34s cubic-bezier(0.16, 1, 0.3, 1) both;
    }

    @media (min-width: 768px) {
        .password-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
    }
    @media (min-width: 1280px) {
        .password-grid { grid-template-columns: repeat(3, minmax(0, 1fr)); }
    }
    @media (min-width: 1680px) {
        .password-grid { grid-template-columns: repeat(4, minmax(0, 1fr)); }
    }

    @keyframes password-card-in {
        from { opacity: 0; transform: translateY(8px) scale(0.985); }
        to { opacity: 1; transform: translateY(0) scale(1); }
    }
</style>
