package main

import (
	"context"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"syscall"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
)

const (
	qsWinW = 520
	qsWinH = 440
	qsHdrH = 98
	qsPadX = 36

	wmQSStatus = WM_USER + 10
	wmQSReady  = WM_USER + 11
	wmQSError  = WM_USER + 12

	idQSCopyID   = 201
	idQSCopyPwd  = 202
	idQSElevate  = 203
	idQSStatusLb = 204
)

var (
	qsHwnd        uintptr
	qsStatHwnd    uintptr
	qsCopyIDBtn   uintptr
	qsCopyPwdBtn  uintptr
	qsID          string
	qsPwd         string
	qsMu          sync.Mutex
	qsStatusText  string
	qsErrorText   string
	qsChildCmd    *exec.Cmd
	qsIsInstalled bool
	qsCfgBackup   []byte
	qsHadCfg      bool
	qsCfgPath     string
	qsHdrBrush    uintptr
	qsCardBrush   uintptr
)

func runQuickSupportApp() {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()

	if serverIP == "" || tenantID == "" {
		msgBox(0, "Este módulo não foi configurado corretamente.\n\nBaixe novamente pelo link de suporte.", "Erro de Configuração", MB_ICONERROR|MB_OK)
		return
	}

	if passwordMode == "one_time" {
		qsPwd = generateSessionPassword(8)
	} else {
		qsPwd = unattendedPassword
	}

	hInst, _, _ = _GetModuleHandleW.Call(0)
	hBrushBg, _, _ = _CreateSolidBrush.Call(clrBodyBg)
	hdrBGR, _, _, _, _, _ := headerColors()
	qsHdrBrush, _, _ = _CreateSolidBrush.Call(hdrBGR)
	qsCardBrush, _, _ = _CreateSolidBrush.Call(clrCardBg)

	cursor, _, _ := _LoadCursorW.Call(0, IDC_ARROW)
	className, _ := windows.UTF16PtrFromString("RDPlusQuickSupport")
	wc := WNDCLASSEX{
		CbSize:        uint32(unsafe.Sizeof(WNDCLASSEX{})),
		LpfnWndProc:   syscall.NewCallback(qsWndProc),
		HInstance:     hInst,
		HCursor:       cursor,
		HbrBackground: hBrushBg,
		LpszClassName: className,
	}
	_RegisterClassExW.Call(uintptr(unsafe.Pointer(&wc)))

	smCX, _, _ := _GetSystemMetrics.Call(0)
	smCY, _, _ := _GetSystemMetrics.Call(1)
	x := (int(smCX) - qsWinW) / 2
	y := (int(smCY) - qsWinH) / 2

	titleStr := brandTitle("Suporte Rápido") + " — Suporte Rápido"
	title, _ := windows.UTF16PtrFromString(titleStr)
	qsHwnd, _, _ = _CreateWindowExW.Call(
		0,
		uintptr(unsafe.Pointer(className)),
		uintptr(unsafe.Pointer(title)),
		WS_OVERLAPPEDWINDOW&^0x00040000,
		uintptr(x), uintptr(y),
		qsWinW, qsWinH,
		0, 0, hInst, 0,
	)

	_ShowWindow.Call(qsHwnd, SW_SHOW)
	_UpdateWindow.Call(qsHwnd)

	go startQuickSupportSession(qsHwnd)

	var msg MSG
	for {
		r, _, _ := _GetMessageW.Call(uintptr(unsafe.Pointer(&msg)), 0, 0, 0)
		if r == 0 {
			break
		}
		_TranslateMessage.Call(uintptr(unsafe.Pointer(&msg)))
		_DispatchMessageW.Call(uintptr(unsafe.Pointer(&msg)))
	}
	cleanupQuickSupport()
}

func qsWndProc(hwnd, msg, wParam, lParam uintptr) uintptr {
	switch msg {
	case WM_CREATE:
		qsCreateControls(hwnd)

	case WM_PAINT:
		var ps PAINTSTRUCT
		hdc, _, _ := _BeginPaint.Call(hwnd, uintptr(unsafe.Pointer(&ps)))
		qsPaintAll(hdc)
		_EndPaint.Call(hwnd, uintptr(unsafe.Pointer(&ps)))
		return 0

	case WM_CTLCOLORSTATIC:
		_SetBkMode.Call(wParam, TRANSPARENT)
		_SetTextColor.Call(wParam, clrMuted)
		_SetBkColor.Call(wParam, clrBodyBg)
		return hBrushBg

	case WM_COMMAND:
		id := wParam & 0xFFFF
		switch id {
		case idQSCopyID:
			if qsID != "" {
				copyToClipboard(hwnd, qsID)
				setWinText(qsCopyIDBtn, "Copiado!")
				go func() {
					time.Sleep(1500 * time.Millisecond)
					setWinText(qsCopyIDBtn, "Copiar ID")
				}()
			}
		case idQSCopyPwd:
			if qsPwd != "" {
				copyToClipboard(hwnd, qsPwd)
				setWinText(qsCopyPwdBtn, "Copiado!")
				go func() {
					time.Sleep(1500 * time.Millisecond)
					setWinText(qsCopyPwdBtn, "Copiar Senha")
				}()
			}
		case idQSElevate:
			cleanupQuickSupport()
			relaunchAsAdmin()
			_PostQuitMessage.Call(0)
		}

	case wmQSStatus:
		qsMu.Lock()
		text := qsStatusText
		qsMu.Unlock()
		setWinText(qsStatHwnd, text)

	case wmQSReady:
		qsMu.Lock()
		id := qsID
		qsMu.Unlock()
		_InvalidateRect.Call(hwnd, 0, 1)
		if id != "" {
			_EnableWindow.Call(qsCopyIDBtn, 1)
		}
		if passwordMode == "one_time" && qsCopyPwdBtn != 0 {
			_EnableWindow.Call(qsCopyPwdBtn, 1)
		}

	case wmQSError:
		qsMu.Lock()
		text := qsErrorText
		qsMu.Unlock()
		setWinText(qsStatHwnd, "Erro: "+text)
		msgBox(hwnd, "Não foi possível iniciar o suporte rápido:\n\n"+text, "Erro", MB_ICONERROR|MB_OK)

	case WM_CLOSE:
		_PostQuitMessage.Call(0)
	}
	r, _, _ := _DefWindowProcW.Call(hwnd, msg, wParam, lParam)
	return r
}

func qsCreateControls(hwnd uintptr) {
	staticClass, _ := windows.UTF16PtrFromString("STATIC")
	btnClass, _ := windows.UTF16PtrFromString("BUTTON")

	statText, _ := windows.UTF16PtrFromString("Preparando sessão segura...")
	qsStatHwnd, _, _ = _CreateWindowExW.Call(
		0, uintptr(unsafe.Pointer(staticClass)),
		uintptr(unsafe.Pointer(statText)),
		WS_CHILD|WS_VISIBLE,
		qsPadX, 304,
		uintptr(qsWinW-qsPadX*2), 24,
		hwnd, idQSStatusLb, hInst, 0,
	)
	hfStat := createFont(12, false)
	_SendMessageW.Call(qsStatHwnd, 0x0030, hfStat, 1)

	copyText, _ := windows.UTF16PtrFromString("Copiar ID")
	copyY := 196
	if passwordMode == "one_time" {
		copyY = 186
	}
	qsCopyIDBtn, _, _ = _CreateWindowExW.Call(
		0, uintptr(unsafe.Pointer(btnClass)),
		uintptr(unsafe.Pointer(copyText)),
		WS_CHILD|WS_VISIBLE,
		uintptr(qsWinW-qsPadX-128), uintptr(copyY),
		106, 34,
		hwnd, idQSCopyID, hInst, 0,
	)
	_EnableWindow.Call(qsCopyIDBtn, 0)
	hfBtn := createFont(12, true)
	_SendMessageW.Call(qsCopyIDBtn, 0x0030, hfBtn, 1)

	if passwordMode == "one_time" {
		pwdBtnText, _ := windows.UTF16PtrFromString("Copiar Senha")
		qsCopyPwdBtn, _, _ = _CreateWindowExW.Call(
			0, uintptr(unsafe.Pointer(btnClass)),
			uintptr(unsafe.Pointer(pwdBtnText)),
			WS_CHILD|WS_VISIBLE,
			uintptr(qsWinW-qsPadX-128), 238,
			106, 30,
			hwnd, idQSCopyPwd, hInst, 0,
		)
		_SendMessageW.Call(qsCopyPwdBtn, 0x0030, createFont(11, true), 1)
	}

	if !windows.GetCurrentProcessToken().IsElevated() {
		elevText, _ := windows.UTF16PtrFromString("Modo Administrador")
		elevBtn, _, _ := _CreateWindowExW.Call(
			0, uintptr(unsafe.Pointer(btnClass)),
			uintptr(unsafe.Pointer(elevText)),
			WS_CHILD|WS_VISIBLE,
			qsPadX, 336,
			175, 32,
			hwnd, idQSElevate, hInst, 0,
		)
		_SendMessageW.Call(elevBtn, 0x0030, createFont(11, false), 1)
	}
}

func qsPaintAll(hdc uintptr) {
	// Header
	hdrBGR, fgBGR, subBGR, hr, hg, hb := headerColors()
	_ = hdrBGR
	hdrRect := RECT{0, 0, qsWinW, qsHdrH}
	_FillRect.Call(hdc, uintptr(unsafe.Pointer(&hdrRect)), qsHdrBrush)

	textX := qsPadX
	if drawnW := drawEmbeddedLogo(hdc, qsPadX, 21, 56, 56, hr, hg, hb); drawnW > 0 {
		textX = qsPadX + drawnW + 14
	} else {
		dotBrush, _, _ := _CreateSolidBrush.Call(accentColorBGR())
		dotPen, _, _ := _CreatePen.Call(PS_SOLID, 0, accentColorBGR())
		_SelectObject.Call(hdc, dotBrush)
		_SelectObject.Call(hdc, dotPen)
		_Ellipse.Call(hdc, qsPadX, 30, qsPadX+12, 42)
		_DeleteObject.Call(dotBrush)
		_DeleteObject.Call(dotPen)
		textX = qsPadX + 20
	}

	_SetBkMode.Call(hdc, TRANSPARENT)
	_SetTextColor.Call(hdc, fgBGR)
	hf1 := createFont(20, true)
	old1, _, _ := _SelectObject.Call(hdc, hf1)
	drawTextW(hdc, textX, 24, brandTitle("Suporte Rápido"))
	_SelectObject.Call(hdc, old1)
	_DeleteObject.Call(hf1)

	_SetTextColor.Call(hdc, subBGR)
	hf2 := createFont(12, false)
	old2, _, _ := _SelectObject.Call(hdc, hf2)
	drawTextW(hdc, textX, 54, brandCompany("Suporte Remoto Rápido"))
	_SelectObject.Call(hdc, old2)
	_DeleteObject.Call(hf2)

	// Body background
	bodyRect := RECT{0, qsHdrH, qsWinW, qsWinH}
	_FillRect.Call(hdc, uintptr(unsafe.Pointer(&bodyRect)), hBrushBg)

	// Welcome text
	_SetTextColor.Call(hdc, clrText)
	hfW := createFont(12, false)
	oldW, _, _ := _SelectObject.Call(hdc, hfW)
	welcome := brandWelcome("Informe o ID abaixo ao técnico. Ao fechar esta janela, o acesso é encerrado.")
	drawTextW(hdc, qsPadX, qsHdrH+20, welcome)
	_SelectObject.Call(hdc, oldW)
	_DeleteObject.Call(hfW)

	// ID Card
	cardTop := int32(158)
	cardBot := int32(286)
	borderPen, _, _ := _CreatePen.Call(PS_SOLID, 1, clrBorder)
	oldPen, _, _ := _SelectObject.Call(hdc, borderPen)
	oldBr, _, _ := _SelectObject.Call(hdc, qsCardBrush)
	_Rectangle.Call(hdc, qsPadX, uintptr(cardTop), qsWinW-qsPadX, uintptr(cardBot))
	_SelectObject.Call(hdc, oldPen)
	_SelectObject.Call(hdc, oldBr)
	_DeleteObject.Call(borderPen)

	_SetTextColor.Call(hdc, clrMuted)
	hfLbl := createFont(11, true)
	oldLbl, _, _ := _SelectObject.Call(hdc, hfLbl)
	drawTextW(hdc, qsPadX+18, int(cardTop)+14, "SEU ID DE SUPORTE")
	_SelectObject.Call(hdc, oldLbl)
	_DeleteObject.Call(hfLbl)

	_SetTextColor.Call(hdc, accentColorBGR())
	hfID := createFont(28, true)
	oldID, _, _ := _SelectObject.Call(hdc, hfID)
	displayID := "Aguardando..."
	qsMu.Lock()
	curID := qsID
	qsMu.Unlock()
	if curID != "" {
		displayID = formatRustDeskID(curID)
	}
	idY := int(cardTop) + 42
	if passwordMode == "one_time" {
		idY = int(cardTop) + 32
	}
	drawTextW(hdc, qsPadX+18, idY, displayID)
	_SelectObject.Call(hdc, oldID)
	_DeleteObject.Call(hfID)

	if passwordMode == "one_time" {
		_SetTextColor.Call(hdc, clrMuted)
		hfPL := createFont(11, true)
		oldPL, _, _ := _SelectObject.Call(hdc, hfPL)
		drawTextW(hdc, qsPadX+18, int(cardTop)+84, "SENHA DA SESSÃO: "+qsPwd)
		_SelectObject.Call(hdc, oldPL)
		_DeleteObject.Call(hfPL)
	}

	// Footer
	_SetTextColor.Call(hdc, clrSubtext)
	hfF := createFont(11, false)
	oldF, _, _ := _SelectObject.Call(hdc, hfF)
	footer := "Powered by RustDesk"
	if sup := brandSupportURL(); sup != "" {
		footer += "  ·  " + sup
	}
	drawTextW(hdc, qsPadX, qsWinH-64, footer)
	_SelectObject.Call(hdc, oldF)
	_DeleteObject.Call(hfF)
}

func startQuickSupportSession(hwnd uintptr) {
	postStatus := func(s string) {
		qsMu.Lock()
		qsStatusText = s
		qsMu.Unlock()
		_PostMessageW.Call(hwnd, wmQSStatus, 0, 0)
	}
	postErr := func(s string) {
		qsMu.Lock()
		qsErrorText = s
		qsMu.Unlock()
		_PostMessageW.Call(hwnd, wmQSError, 0, 0)
	}

	// Use installed RustDesk if present; otherwise download into per-user LocalAppData (no admin required)
	exePath := `C:\Program Files\RustDesk\rustdesk.exe`
	isInstalled := false
	if fi, err := os.Stat(exePath); err == nil && fi.Size() > 5*1024*1024 {
		isInstalled = true
	} else {
		baseDir := os.Getenv("LOCALAPPDATA")
		if baseDir == "" {
			baseDir = os.TempDir()
		}
		qsDir := filepath.Join(baseDir, "RustDeskPlusQS")
		if err := os.MkdirAll(qsDir, 0755); err != nil {
			postErr("Não foi possível criar pasta temporária: " + err.Error())
			return
		}
		exePath = filepath.Join(qsDir, "rustdesk.exe")
		needDownload := true
		if fi, err := os.Stat(exePath); err == nil && fi.Size() > 5*1024*1024 {
			needDownload = false
		}
		if needDownload {
			_ = os.Remove(exePath)
			postStatus("Baixando RustDesk...")
			if err := downloadRustDeskWithFallback(exePath, func(pct int) {
				postStatus(fmt.Sprintf("Baixando RustDesk... %d%%", pct))
			}); err != nil {
				postErr("Falha no download: " + err.Error())
				return
			}
		}
	}
	qsIsInstalled = isInstalled

	postStatus("Configurando conexão segura...")
	appData, _ := os.UserConfigDir()
	cfgDir := filepath.Join(appData, "RustDesk", "config")
	_ = os.MkdirAll(cfgDir, 0755)
	qsCfgPath = filepath.Join(cfgDir, "RustDesk2.toml")
	if prev, err := os.ReadFile(qsCfgPath); err == nil {
		qsCfgBackup = prev
		qsHadCfg = true
	}

	var sb strings.Builder
	fmt.Fprintf(&sb, "rendezvous_server = '%s:21116'\n", serverIP)
	sb.WriteString("nat_type = 1\nserial = 0\n\n[options]\n")
	fmt.Fprintf(&sb, "key = '%s'\n", serverKey)
	fmt.Fprintf(&sb, "custom-rendezvous-server = '%s'\n", serverIP)
	fmt.Fprintf(&sb, "relay-server = '%s'\n", serverIP)
	if eff := tenantAPIURL(apiURL, tenantID); eff != "" {
		fmt.Fprintf(&sb, "api-server = '%s'\n", eff)
	}
	if qsPwd != "" {
		fmt.Fprintf(&sb, "permanent-password = '%s'\n", qsPwd)
	}
	sb.WriteString("verification-method = 'use-both-passwords'\n")
	sb.WriteString("approve-mode = ''\n")
	if err := os.WriteFile(qsCfgPath, []byte(sb.String()), 0644); err != nil {
		postErr("Falha ao gravar configuração: " + err.Error())
		return
	}

	rustdeskExe = exePath
	{
		ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
		optCmd := exec.CommandContext(ctx, exePath, "--option", "verification-method", "use-both-passwords")
		optCmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true}
		_ = optCmd.Run()
		cancel()
	}
	if qsPwd != "" {
		setRustDeskPasswordQuick(exePath, qsPwd)
	}

	postStatus("Iniciando sessão de suporte...")
	if !isInstalled {
		cmd := exec.Command(exePath, "--server")
		cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true}
		if err := cmd.Start(); err != nil {
			postErr("Falha ao iniciar RustDesk portátil: " + err.Error())
			return
		}
		qsChildCmd = cmd
	} else {
		scStart := exec.Command("sc", "start", "RustDesk")
		scStart.SysProcAttr = &syscall.SysProcAttr{HideWindow: true}
		_ = scStart.Run()
		cmd := exec.Command(exePath, "--tray")
		cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true}
		if err := cmd.Start(); err == nil {
			qsChildCmd = cmd
		}
	}

	for i := 0; i < 60; i++ {
		if id := getRustDeskID(exePath); id != "" {
			qsMu.Lock()
			qsID = id
			qsMu.Unlock()
			if qsPwd != "" {
				setRustDeskPasswordQuick(exePath, qsPwd)
			}
			reportModuleCheckin(id)
			postStatus("Pronto para atendimento — aguarde o técnico conectar.")
			_PostMessageW.Call(hwnd, wmQSReady, 0, 0)
			return
		}
		time.Sleep(500 * time.Millisecond)
	}
	postStatus("RustDesk iniciado. Caso o ID não apareça, reabra este módulo.")
}

func cleanupQuickSupport() {
	if qsChildCmd != nil && qsChildCmd.Process != nil {
		_ = qsChildCmd.Process.Kill()
		qsChildCmd = nil
	}
	if !qsIsInstalled && rustdeskExe != "" && strings.Contains(strings.ToLower(rustdeskExe), "rustdeskplusqs") {
		psCmd := exec.Command(
			"powershell", "-NoProfile", "-WindowStyle", "Hidden", "-Command",
			`Get-Process rustdesk -ErrorAction SilentlyContinue | Where-Object { $_.Path -like '*RustDeskPlusQS*' } | Stop-Process -Force -ErrorAction SilentlyContinue`,
		)
		psCmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true}
		_ = psCmd.Run()
	}
	if qsCfgPath != "" {
		if qsHadCfg {
			_ = os.WriteFile(qsCfgPath, qsCfgBackup, 0644)
		} else {
			_ = os.Remove(qsCfgPath)
		}
		qsCfgPath = ""
	}
}
