package main

// RustDesk Plus QuickSupport — TeamViewer-style single immutable binary.
//
// Zero administrative helpers (no schtasks, no sc, no taskkill, no PowerShell).
// Reads the module slug from its own filename (e.g. `Suporte--central-medica.exe`
// or `central-medica.exe`), fetches dynamic branding and server config over HTTPS,
// runs the official RustDesk binary in portable mode under a Win32 Job Object so
// closing this window cleanly terminates the session, and sends an ephemeral
// session password over HTTPS for 1-click Easy Access.

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/json"
	"fmt"
	"image"
	_ "image/png"
	"io"
	"math"
	"math/big"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"
	"unicode/utf16"
	"unsafe"

	"golang.org/x/sys/windows"
)

// Single build-time constant — keeps the binary identical across all modules.
var defaultAPIURL = ""

const fallbackRustDeskURL = "https://github.com/rustdesk/rustdesk/releases/download/1.4.9/rustdesk-1.4.9-x86_64.exe"

// ── Win32 DLLs + Procedures ───────────────────────────────────────────────────
var (
	user32   = windows.NewLazySystemDLL("user32.dll")
	kernel32 = windows.NewLazySystemDLL("kernel32.dll")
	gdi32    = windows.NewLazySystemDLL("gdi32.dll")
	comctl32 = windows.NewLazySystemDLL("comctl32.dll")
	shell32  = windows.NewLazySystemDLL("shell32.dll")

	_RegisterClassExW          = user32.NewProc("RegisterClassExW")
	_CreateWindowExW           = user32.NewProc("CreateWindowExW")
	_ShowWindow                = user32.NewProc("ShowWindow")
	_UpdateWindow              = user32.NewProc("UpdateWindow")
	_GetMessageW               = user32.NewProc("GetMessageW")
	_TranslateMessage          = user32.NewProc("TranslateMessage")
	_DispatchMessageW          = user32.NewProc("DispatchMessageW")
	_DefWindowProcW            = user32.NewProc("DefWindowProcW")
	_PostQuitMessage           = user32.NewProc("PostQuitMessage")
	_PostMessageW              = user32.NewProc("PostMessageW")
	_SendMessageW              = user32.NewProc("SendMessageW")
	_SetWindowTextW            = user32.NewProc("SetWindowTextW")
	_EnableWindow              = user32.NewProc("EnableWindow")
	_MessageBoxW               = user32.NewProc("MessageBoxW")
	_LoadCursorW               = user32.NewProc("LoadCursorW")
	_FillRect                  = user32.NewProc("FillRect")
	_BeginPaint                = user32.NewProc("BeginPaint")
	_EndPaint                  = user32.NewProc("EndPaint")
	_InvalidateRect            = user32.NewProc("InvalidateRect")
	_GetSystemMetrics          = user32.NewProc("GetSystemMetrics")
	_SetProcessDpiAwarenessCtx = user32.NewProc("SetProcessDpiAwarenessContext")
	_GetDpiForSystem           = user32.NewProc("GetDpiForSystem")
	_OpenClipboard             = user32.NewProc("OpenClipboard")
	_EmptyClipboard            = user32.NewProc("EmptyClipboard")
	_SetClipboardData          = user32.NewProc("SetClipboardData")
	_CloseClipboard            = user32.NewProc("CloseClipboard")
	_GetModuleHandleW          = kernel32.NewProc("GetModuleHandleW")
	_GlobalAlloc               = kernel32.NewProc("GlobalAlloc")
	_GlobalLock                = kernel32.NewProc("GlobalLock")
	_GlobalUnlock              = kernel32.NewProc("GlobalUnlock")
	_CreateJobObjectW          = kernel32.NewProc("CreateJobObjectW")
	_SetInformationJobObject   = kernel32.NewProc("SetInformationJobObject")
	_AssignProcessToJobObject  = kernel32.NewProc("AssignProcessToJobObject")
	_CreateSolidBrush          = gdi32.NewProc("CreateSolidBrush")
	_DeleteObject              = gdi32.NewProc("DeleteObject")
	_SetTextColor              = gdi32.NewProc("SetTextColor")
	_SetBkColor                = gdi32.NewProc("SetBkColor")
	_SetBkMode                 = gdi32.NewProc("SetBkMode")
	_CreateFontW               = gdi32.NewProc("CreateFontW")
	_SelectObject              = gdi32.NewProc("SelectObject")
	_TextOutW                  = gdi32.NewProc("TextOutW")
	_Ellipse                   = gdi32.NewProc("Ellipse")
	_CreatePen                 = gdi32.NewProc("CreatePen")
	_Rectangle                 = gdi32.NewProc("Rectangle")
	_RoundRect                 = gdi32.NewProc("RoundRect")
	_StretchDIBits             = gdi32.NewProc("StretchDIBits")
	_InitCommonControlsEx      = comctl32.NewProc("InitCommonControlsEx")
	_ShellExecuteW             = shell32.NewProc("ShellExecuteW")
)

// ── Win32 Constants ───────────────────────────────────────────────────────────
const (
	wsOverlapped       = 0x00000000
	wsCaption          = 0x00C00000
	wsSysMenu          = 0x00080000
	wsMinimizeBox      = 0x00020000
	wsVisible          = 0x10000000
	wsChild            = 0x40000000
	wsOverlappedWindow = wsOverlapped | wsCaption | wsSysMenu | wsMinimizeBox

	wmCreate        = 0x0001
	wmPaint         = 0x000F
	wmClose         = 0x0010
	wmCommand       = 0x0111
	wmCtlColorStat  = 0x0138
	wmUser          = 0x0400
	wmQSStatus      = wmUser + 10
	wmQSReady       = wmUser + 11
	wmQSError       = wmUser + 12
	wmQSBrandLoaded = wmUser + 13

	idcArrow    = 32512
	transparent = 1
	swShow      = 5
	psSolid     = 0
	mbOK        = 0x00000000
	mbIconError = 0x00000010

	cfUnicodeText = 13
	gmemMoveable  = 0x0002
	dibRGBColors  = 0
	srcCopy       = 0x00CC0020
	biRGB         = 0

	jobObjectExtendedLimitInfo = 9
	jobObjectLimitKillOnClose  = 0x00002000

	iccStandardClasses = 0x00004000
	clearTypeQuality   = 5
	outTTPrecis        = 4
	ffSwiss            = 0x20

	idCopyID   = 201
	idCopyPwd  = 202
	idElevate  = 203
	idStatusLb = 204

	baseWinW = 540
	baseWinH = 440
	baseHdrH = 104
	basePadX = 36

	clrBodyBg  = 0x00FCFAF8
	clrCardBg  = 0x00FFFFFF
	clrText    = 0x00332920
	clrSubtext = 0x00B8A394
	clrMuted   = 0x008B7464
	clrBorder  = 0x00E8E0DC
)

// ── Win32 Structs ─────────────────────────────────────────────────────────────
type wndClassEx struct {
	CbSize        uint32
	Style         uint32
	LpfnWndProc   uintptr
	CbClsExtra    int32
	CbWndExtra    int32
	HInstance     uintptr
	HIcon         uintptr
	HCursor       uintptr
	HbrBackground uintptr
	LpszMenuName  *uint16
	LpszClassName *uint16
	HIconSm       uintptr
}

type winMsg struct {
	Hwnd    uintptr
	Message uint32
	WParam  uintptr
	LParam  uintptr
	Time    uint32
	Pt      [2]int32
}

type initCommonControlsEx struct {
	DwSize uint32
	DwICC  uint32
}

type rect struct{ Left, Top, Right, Bottom int32 }

type paintStruct struct {
	Hdc         uintptr
	FErase      int32
	RcPaint     rect
	FRestore    int32
	FIncUpdate  int32
	RgbReserved [32]byte
}

type bitmapInfoHeader struct {
	BiSize          uint32
	BiWidth         int32
	BiHeight        int32
	BiPlanes        uint16
	BiBitCount      uint16
	BiCompression   uint32
	BiSizeImage     uint32
	BiXPelsPerMeter int32
	BiYPelsPerMeter int32
	BiClrUsed       uint32
	BiClrImportant  uint32
}

type bitmapInfo struct {
	BmiHeader bitmapInfoHeader
	BmiColors [1]uint32
}

type ioCounters struct {
	ReadOperationCount  uint64
	WriteOperationCount uint64
	OtherOperationCount uint64
	ReadTransferCount   uint64
	WriteTransferCount  uint64
	OtherTransferCount  uint64
}

type jobObjectBasicLimitInfo struct {
	PerProcessUserTimeLimit int64
	PerJobUserTimeLimit     int64
	LimitFlags              uint32
	MinimumWorkingSetSize   uintptr
	MaximumWorkingSetSize   uintptr
	ActiveProcessLimit      uint32
	Affinity                uintptr
	PriorityClass           uint32
	SchedulingClass         uint32
}

type jobObjectExtendedLimitInfoStruct struct {
	BasicLimitInformation jobObjectBasicLimitInfo
	IoInfo                ioCounters
	ProcessMemoryLimit    uintptr
	JobMemoryLimit        uintptr
	PeakProcessMemoryUsed uintptr
	PeakJobMemoryUsed     uintptr
}

// ── Dynamic Brand Payload from /api/modules/{slug}/meta ─────────────────────
type moduleMeta struct {
	Slug         string `json:"slug"`
	ModuleType   string `json:"module_type"`
	Name         string `json:"name"`
	Title        string `json:"title"`
	WelcomeText  string `json:"welcome_text"`
	CompanyName  string `json:"company_name"`
	SupportURL   string `json:"support_url"`
	HeaderColor  string `json:"header_color"`
	AccentColor  string `json:"accent_color"`
	PasswordMode string `json:"password_mode"`
	HasLogo      bool   `json:"has_logo"`
	ServerIP     string `json:"server_ip"`
	ServerKey    string `json:"server_key"`
	TenantID     string `json:"tenant_id"`
}

// ── Runtime State ─────────────────────────────────────────────────────────────
var (
	digitsOnlyRe = regexp.MustCompile(`\b(\d{6,15})\b`)
	tomlIDRe     = regexp.MustCompile(`(?m)^\s*id\s*=\s*['"]?(\d{6,15})['"]?\s*$`)
	dupSuffixRe  = regexp.MustCompile(`\s*\(\d+\)\s*$`)
	slugCleanRe  = regexp.MustCompile(`[^a-z0-9-]+`)

	hInst       uintptr
	dpiScale    = 1.0
	hBrushBg    uintptr
	hBrushHdr   uintptr
	hBrushCard  uintptr
	hwndMain    uintptr
	hwndStatus  uintptr
	hwndCopyID  uintptr
	hwndCopyPwd uintptr
	ctrlFonts   []uintptr

	stateMu     sync.Mutex
	brand       moduleMeta
	logoBytes   []byte
	logoBGRA    []byte
	logoW       int
	logoH       int
	logoBgRGB   [3]uint8
	logoReady   bool
	statusText  = "Conectando ao servidor de suporte..."
	errorText   string
	qsID        string
	qsPwd       string
	showOneTime bool

	qsChildCmd *exec.Cmd
	jobHandle  windows.Handle
	cfgBackup  []byte
	hadCfg     bool
	cfgPath    string
	isPortable bool
)

func dp(v int) int {
	return int(math.Round(float64(v) * dpiScale))
}

func initDPI() {
	// DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = (DPI_AWARENESS_CONTEXT)-4
	_ = _SetProcessDpiAwarenessCtx.Find()
	if _SetProcessDpiAwarenessCtx.Find() == nil {
		ctxVal := ^uintptr(3)
		_SetProcessDpiAwarenessCtx.Call(ctxVal)
	}
	dpi := 96.0
	if _GetDpiForSystem.Find() == nil {
		r, _, _ := _GetDpiForSystem.Call()
		if r >= 96 && r <= 384 {
			dpi = float64(r)
		}
	}
	scale := dpi / 96.0
	if scale < 1.0 {
		scale = 1.0
	}
	if scale > 3.0 {
		scale = 3.0
	}
	dpiScale = scale
}

func main() {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()

	initDPI()
	icc := initCommonControlsEx{DwSize: uint32(unsafe.Sizeof(initCommonControlsEx{})), DwICC: iccStandardClasses}
	_InitCommonControlsEx.Call(uintptr(unsafe.Pointer(&icc)))

	apiBase := strings.TrimRight(strings.TrimSpace(defaultAPIURL), "/")
	if apiBase == "" {
		msgBox(0, "Este módulo não possui URL do servidor configurada.", "Erro de Configuração", mbIconError|mbOK)
		return
	}

	slug := resolveSlug()
	if slug == "" {
		msgBox(0, "Não foi possível identificar o módulo pelo nome do arquivo.\n\nBaixe novamente pelo link de suporte.", "Erro de Configuração", mbIconError|mbOK)
		return
	}

	brand = moduleMeta{
		Slug:         slug,
		Title:        "Suporte Rápido",
		CompanyName:  "Suporte Remoto",
		WelcomeText:  "Informe o ID abaixo ao técnico. Ao fechar esta janela, o acesso é encerrado.",
		HeaderColor:  "#0F172A",
		AccentColor:  "#059669",
		PasswordMode: "tenant",
	}
	qsPwd = generatePassword(10)

	hInst, _, _ = _GetModuleHandleW.Call(0)
	hBrushBg, _, _ = _CreateSolidBrush.Call(clrBodyBg)
	hdrBGR, _, _, _, _, _ := headerColors(brand.HeaderColor)
	hBrushHdr, _, _ = _CreateSolidBrush.Call(hdrBGR)
	hBrushCard, _, _ = _CreateSolidBrush.Call(clrCardBg)

	cursor, _, _ := _LoadCursorW.Call(0, idcArrow)
	className, _ := windows.UTF16PtrFromString("RDPlusQuickSupportV2")
	wc := wndClassEx{
		CbSize:        uint32(unsafe.Sizeof(wndClassEx{})),
		LpfnWndProc:   syscall.NewCallback(wndProc),
		HInstance:     hInst,
		HCursor:       cursor,
		HbrBackground: hBrushBg,
		LpszClassName: className,
	}
	_RegisterClassExW.Call(uintptr(unsafe.Pointer(&wc)))

	smCX, _, _ := _GetSystemMetrics.Call(0)
	smCY, _, _ := _GetSystemMetrics.Call(1)
	w := dp(baseWinW)
	h := dp(baseWinH)
	x := (int(smCX) - w) / 2
	y := (int(smCY) - h) / 2

	titlePtr, _ := windows.UTF16PtrFromString("Suporte Rápido")
	hwndMain, _, _ = _CreateWindowExW.Call(
		0,
		uintptr(unsafe.Pointer(className)),
		uintptr(unsafe.Pointer(titlePtr)),
		wsOverlappedWindow&^0x00040000,
		uintptr(x), uintptr(y),
		uintptr(w), uintptr(h),
		0, 0, hInst, 0,
	)

	_ShowWindow.Call(hwndMain, swShow)
	_UpdateWindow.Call(hwndMain)

	go runSession(hwndMain, apiBase, slug)

	var msg winMsg
	for {
		r, _, _ := _GetMessageW.Call(uintptr(unsafe.Pointer(&msg)), 0, 0, 0)
		if r == 0 {
			break
		}
		_TranslateMessage.Call(uintptr(unsafe.Pointer(&msg)))
		_DispatchMessageW.Call(uintptr(unsafe.Pointer(&msg)))
	}
	cleanup()
}

func resolveSlug() string {
	for i := 1; i < len(os.Args); i++ {
		if strings.EqualFold(os.Args[i], "--slug") && i+1 < len(os.Args) {
			return cleanSlug(os.Args[i+1])
		}
		if strings.HasPrefix(strings.ToLower(os.Args[i]), "--slug=") {
			return cleanSlug(os.Args[i][7:])
		}
	}
	base := filepath.Base(os.Args[0])
	ext := filepath.Ext(base)
	stem := strings.TrimSuffix(base, ext)
	stem = dupSuffixRe.ReplaceAllString(stem, "")
	if idx := strings.LastIndex(stem, "--"); idx >= 0 {
		stem = stem[idx+2:]
	}
	return cleanSlug(stem)
}

func cleanSlug(s string) string {
	s = strings.ToLower(strings.TrimSpace(s))
	s = slugCleanRe.ReplaceAllString(s, "-")
	return strings.Trim(s, "-")
}

func wndProc(hwnd, msg, wParam, lParam uintptr) uintptr {
	switch msg {
	case wmCreate:
		createControls(hwnd)

	case wmPaint:
		var ps paintStruct
		hdc, _, _ := _BeginPaint.Call(hwnd, uintptr(unsafe.Pointer(&ps)))
		paintAll(hdc)
		_EndPaint.Call(hwnd, uintptr(unsafe.Pointer(&ps)))
		return 0

	case wmCtlColorStat:
		_SetBkMode.Call(wParam, transparent)
		_SetTextColor.Call(wParam, clrMuted)
		_SetBkColor.Call(wParam, clrBodyBg)
		return hBrushBg

	case wmCommand:
		id := wParam & 0xFFFF
		switch id {
		case idCopyID:
			stateMu.Lock()
			val := qsID
			stateMu.Unlock()
			if val != "" {
				copyToClipboard(hwnd, val)
				setWinText(hwndCopyID, "Copiado!")
				go func() {
					time.Sleep(1500 * time.Millisecond)
					setWinText(hwndCopyID, "Copiar ID")
				}()
			}
		case idCopyPwd:
			stateMu.Lock()
			val := qsPwd
			stateMu.Unlock()
			if val != "" {
				copyToClipboard(hwnd, val)
				setWinText(hwndCopyPwd, "Copiado!")
				go func() {
					time.Sleep(1500 * time.Millisecond)
					setWinText(hwndCopyPwd, "Copiar Senha")
				}()
			}
		case idElevate:
			cleanup()
			relaunchAsAdmin()
			_PostQuitMessage.Call(0)
		}

	case wmQSBrandLoaded:
		stateMu.Lock()
		b := brand
		oneTime := showOneTime
		stateMu.Unlock()

		hdrBGR, _, _, _, _, _ := headerColors(b.HeaderColor)
		if hBrushHdr != 0 {
			_DeleteObject.Call(hBrushHdr)
		}
		hBrushHdr, _, _ = _CreateSolidBrush.Call(hdrBGR)
		logoReady = false
		title := b.Title
		if strings.TrimSpace(title) == "" {
			title = "Suporte Rápido"
		}
		setWinText(hwnd, title+" — Suporte Rápido")
		if oneTime && hwndCopyPwd == 0 {
			btnClass, _ := windows.UTF16PtrFromString("BUTTON")
			pwdText, _ := windows.UTF16PtrFromString("Copiar Senha")
			hwndCopyPwd, _, _ = _CreateWindowExW.Call(
				0, uintptr(unsafe.Pointer(btnClass)),
				uintptr(unsafe.Pointer(pwdText)),
				wsChild|wsVisible,
				uintptr(dp(baseWinW-basePadX-136)), uintptr(dp(244)),
				uintptr(dp(114)), uintptr(dp(30)),
				hwnd, idCopyPwd, hInst, 0,
			)
			hf := createFont(12, 600)
			ctrlFonts = append(ctrlFonts, hf)
			_SendMessageW.Call(hwndCopyPwd, 0x0030, hf, 1)
		}
		_InvalidateRect.Call(hwnd, 0, 1)

	case wmQSStatus:
		stateMu.Lock()
		text := statusText
		stateMu.Unlock()
		setWinText(hwndStatus, text)

	case wmQSReady:
		stateMu.Lock()
		id := qsID
		stateMu.Unlock()
		_InvalidateRect.Call(hwnd, 0, 1)
		if id != "" {
			_EnableWindow.Call(hwndCopyID, 1)
		}
		if hwndCopyPwd != 0 {
			_EnableWindow.Call(hwndCopyPwd, 1)
		}

	case wmQSError:
		stateMu.Lock()
		text := errorText
		stateMu.Unlock()
		setWinText(hwndStatus, "Erro: "+text)
		msgBox(hwnd, "Não foi possível iniciar o suporte rápido:\n\n"+text, "Erro", mbIconError|mbOK)

	case wmClose:
		_PostQuitMessage.Call(0)
	}
	r, _, _ := _DefWindowProcW.Call(hwnd, msg, wParam, lParam)
	return r
}

func createControls(hwnd uintptr) {
	staticClass, _ := windows.UTF16PtrFromString("STATIC")
	btnClass, _ := windows.UTF16PtrFromString("BUTTON")

	statPtr, _ := windows.UTF16PtrFromString("Conectando ao servidor de suporte...")
	hwndStatus, _, _ = _CreateWindowExW.Call(
		0, uintptr(unsafe.Pointer(staticClass)),
		uintptr(unsafe.Pointer(statPtr)),
		wsChild|wsVisible,
		uintptr(dp(basePadX)), uintptr(dp(312)),
		uintptr(dp(baseWinW-basePadX*2)), uintptr(dp(26)),
		hwnd, idStatusLb, hInst, 0,
	)
	hfStat := createFont(13, 400)
	ctrlFonts = append(ctrlFonts, hfStat)
	_SendMessageW.Call(hwndStatus, 0x0030, hfStat, 1)

	copyPtr, _ := windows.UTF16PtrFromString("Copiar ID")
	hwndCopyID, _, _ = _CreateWindowExW.Call(
		0, uintptr(unsafe.Pointer(btnClass)),
		uintptr(unsafe.Pointer(copyPtr)),
		wsChild|wsVisible,
		uintptr(dp(baseWinW-basePadX-136)), uintptr(dp(198)),
		uintptr(dp(114)), uintptr(dp(38)),
		hwnd, idCopyID, hInst, 0,
	)
	_EnableWindow.Call(hwndCopyID, 0)
	hfCopy := createFont(13, 600)
	ctrlFonts = append(ctrlFonts, hfCopy)
	_SendMessageW.Call(hwndCopyID, 0x0030, hfCopy, 1)

	if !windows.GetCurrentProcessToken().IsElevated() {
		elevPtr, _ := windows.UTF16PtrFromString("Modo Administrador")
		elevBtn, _, _ := _CreateWindowExW.Call(
			0, uintptr(unsafe.Pointer(btnClass)),
			uintptr(unsafe.Pointer(elevPtr)),
			wsChild|wsVisible,
			uintptr(dp(basePadX)), uintptr(dp(344)),
			uintptr(dp(186)), uintptr(dp(34)),
			hwnd, idElevate, hInst, 0,
		)
		hfElev := createFont(12, 400)
		ctrlFonts = append(ctrlFonts, hfElev)
		_SendMessageW.Call(elevBtn, 0x0030, hfElev, 1)
	}
}

func paintAll(hdc uintptr) {
	stateMu.Lock()
	b := brand
	curID := qsID
	curPwd := qsPwd
	oneTime := showOneTime
	rawLogo := logoBytes
	stateMu.Unlock()

	winW := dp(baseWinW)
	winH := dp(baseWinH)
	hdrH := dp(baseHdrH)
	padX := dp(basePadX)

	_, fgBGR, subBGR, hr, hg, hb := headerColors(b.HeaderColor)
	hdrRect := rect{0, 0, int32(winW), int32(hdrH)}
	_FillRect.Call(hdc, uintptr(unsafe.Pointer(&hdrRect)), hBrushHdr)

	textX := padX
	if drawnW := drawLogo(hdc, rawLogo, padX, dp(26), dp(52), dp(52), hr, hg, hb); drawnW > 0 {
		textX = padX + drawnW + dp(14)
	} else {
		dotBGR := parseHexBGR(b.AccentColor, 0x00699605)
		dotBrush, _, _ := _CreateSolidBrush.Call(dotBGR)
		dotPen, _, _ := _CreatePen.Call(psSolid, 0, dotBGR)
		_SelectObject.Call(hdc, dotBrush)
		_SelectObject.Call(hdc, dotPen)
		_Ellipse.Call(hdc, uintptr(padX), uintptr(dp(34)), uintptr(padX+dp(12)), uintptr(dp(46)))
		_DeleteObject.Call(dotBrush)
		_DeleteObject.Call(dotPen)
		textX = padX + dp(22)
	}

	title := b.Title
	if strings.TrimSpace(title) == "" {
		title = "Suporte Rápido"
	}
	company := b.CompanyName
	if strings.TrimSpace(company) == "" {
		company = "Suporte Remoto Rápido"
	}
	welcome := b.WelcomeText
	if strings.TrimSpace(welcome) == "" {
		welcome = "Informe o ID abaixo ao técnico. Ao fechar esta janela, o acesso é encerrado."
	}

	_SetBkMode.Call(hdc, transparent)
	_SetTextColor.Call(hdc, fgBGR)
	hf1 := createFont(21, 700)
	old1, _, _ := _SelectObject.Call(hdc, hf1)
	drawTextW(hdc, textX, dp(26), title)
	_SelectObject.Call(hdc, old1)
	_DeleteObject.Call(hf1)

	_SetTextColor.Call(hdc, subBGR)
	hf2 := createFont(13, 400)
	old2, _, _ := _SelectObject.Call(hdc, hf2)
	drawTextW(hdc, textX, dp(57), company)
	_SelectObject.Call(hdc, old2)
	_DeleteObject.Call(hf2)

	bodyRect := rect{0, int32(hdrH), int32(winW), int32(winH)}
	_FillRect.Call(hdc, uintptr(unsafe.Pointer(&bodyRect)), hBrushBg)

	_SetTextColor.Call(hdc, clrText)
	hfW := createFont(13, 400)
	oldW, _, _ := _SelectObject.Call(hdc, hfW)
	drawTextW(hdc, padX, hdrH+dp(20), welcome)
	_SelectObject.Call(hdc, oldW)
	_DeleteObject.Call(hfW)

	cardTop := dp(164)
	cardBot := dp(294)
	borderPen, _, _ := _CreatePen.Call(psSolid, 1, clrBorder)
	oldPen, _, _ := _SelectObject.Call(hdc, borderPen)
	oldBr, _, _ := _SelectObject.Call(hdc, hBrushCard)
	_RoundRect.Call(hdc, uintptr(padX), uintptr(cardTop), uintptr(winW-padX), uintptr(cardBot), uintptr(dp(12)), uintptr(dp(12)))
	_SelectObject.Call(hdc, oldPen)
	_SelectObject.Call(hdc, oldBr)
	_DeleteObject.Call(borderPen)

	_SetTextColor.Call(hdc, clrMuted)
	hfLbl := createFont(11, 600)
	oldLbl, _, _ := _SelectObject.Call(hdc, hfLbl)
	drawTextW(hdc, padX+dp(20), cardTop+dp(16), "SEU ID DE SUPORTE")
	_SelectObject.Call(hdc, oldLbl)
	_DeleteObject.Call(hfLbl)

	_SetTextColor.Call(hdc, parseHexBGR(b.AccentColor, 0x00699605))
	hfID := createFont(30, 700)
	oldID, _, _ := _SelectObject.Call(hdc, hfID)
	displayID := "Aguardando..."
	if curID != "" {
		displayID = formatRustDeskID(curID)
	}
	idY := cardTop + dp(44)
	if oneTime {
		idY = cardTop + dp(34)
	}
	drawTextW(hdc, padX+dp(20), idY, displayID)
	_SelectObject.Call(hdc, oldID)
	_DeleteObject.Call(hfID)

	if oneTime {
		_SetTextColor.Call(hdc, clrMuted)
		hfPL := createFont(12, 600)
		oldPL, _, _ := _SelectObject.Call(hdc, hfPL)
		drawTextW(hdc, padX+dp(20), cardTop+dp(88), "SENHA DA SESSÃO: "+curPwd)
		_SelectObject.Call(hdc, oldPL)
		_DeleteObject.Call(hfPL)
	}

	_SetTextColor.Call(hdc, clrSubtext)
	hfF := createFont(11, 400)
	oldF, _, _ := _SelectObject.Call(hdc, hfF)
	footer := "Powered by RustDesk"
	if strings.TrimSpace(b.SupportURL) != "" {
		footer += "  ·  " + strings.TrimSpace(b.SupportURL)
	}
	drawTextW(hdc, padX, winH-dp(62), footer)
	_SelectObject.Call(hdc, oldF)
	_DeleteObject.Call(hfF)
}

func runSession(hwnd uintptr, apiBase, slug string) {
	postStatus := func(s string) {
		stateMu.Lock()
		statusText = s
		stateMu.Unlock()
		_PostMessageW.Call(hwnd, wmQSStatus, 0, 0)
	}
	postErr := func(s string) {
		stateMu.Lock()
		errorText = s
		stateMu.Unlock()
		_PostMessageW.Call(hwnd, wmQSError, 0, 0)
	}

	// 1. Fetch dynamic branding + server config over HTTPS
	meta, err := fetchMeta(apiBase, slug)
	if err != nil {
		postErr("Falha ao carregar configuração do módulo: " + err.Error())
		return
	}
	if meta.ServerIP == "" || meta.ServerKey == "" || meta.TenantID == "" {
		postErr("Configuração do servidor incompleta para este módulo.")
		return
	}

	var fetchedLogo []byte
	if meta.HasLogo {
		fetchedLogo = fetchBytes(apiBase+"/api/modules/"+slug+"/logo.png", 512*1024)
	}

	stateMu.Lock()
	brand = *meta
	logoBytes = fetchedLogo
	showOneTime = meta.PasswordMode == "one_time"
	sessionPwd := qsPwd
	stateMu.Unlock()
	_PostMessageW.Call(hwnd, wmQSBrandLoaded, 0, 0)

	// 2. Locate installed RustDesk or download portable official RustDesk
	exePath := `C:\Program Files\RustDesk\rustdesk.exe`
	installed := false
	if fi, err := os.Stat(exePath); err == nil && fi.Size() > 5*1024*1024 {
		installed = true
	} else {
		baseDir := os.Getenv("LOCALAPPDATA")
		if baseDir == "" {
			baseDir = os.TempDir()
		}
		qsDir := filepath.Join(baseDir, "RustDeskPlusQS")
		if err := os.MkdirAll(qsDir, 0755); err != nil {
			postErr("Não foi possível criar pasta de suporte: " + err.Error())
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
			primary := apiBase + "/downloads/rustdesk-latest.exe"
			if err := downloadAtomic(primary, exePath, func(pct int) {
				postStatus(fmt.Sprintf("Baixando RustDesk... %d%%", pct))
			}); err != nil {
				if err2 := downloadAtomic(fallbackRustDeskURL, exePath, func(pct int) {
					postStatus(fmt.Sprintf("Baixando RustDesk... %d%%", pct))
				}); err2 != nil {
					postErr("Falha no download do RustDesk: " + err2.Error())
					return
				}
			}
		}
	}
	isPortable = !installed

	// 3. Configure per-user RustDesk2.toml (restored cleanly on exit)
	postStatus("Configurando conexão segura...")
	appData, _ := os.UserConfigDir()
	cfgDir := filepath.Join(appData, "RustDesk", "config")
	_ = os.MkdirAll(cfgDir, 0755)
	cfgPath = filepath.Join(cfgDir, "RustDesk2.toml")
	if prev, err := os.ReadFile(cfgPath); err == nil {
		cfgBackup = prev
		hadCfg = true
	}

	var sb strings.Builder
	fmt.Fprintf(&sb, "rendezvous_server = '%s:21116'\n", meta.ServerIP)
	sb.WriteString("nat_type = 1\nserial = 0\n\n[options]\n")
	fmt.Fprintf(&sb, "key = '%s'\n", meta.ServerKey)
	fmt.Fprintf(&sb, "custom-rendezvous-server = '%s'\n", meta.ServerIP)
	fmt.Fprintf(&sb, "relay-server = '%s'\n", meta.ServerIP)
	fmt.Fprintf(&sb, "api-server = '%s/t/%s'\n", apiBase, meta.TenantID)
	fmt.Fprintf(&sb, "permanent-password = '%s'\n", sessionPwd)
	sb.WriteString("verification-method = 'use-both-passwords'\n")
	sb.WriteString("approve-mode = ''\n")
	if err := os.WriteFile(cfgPath, []byte(sb.String()), 0644); err != nil {
		postErr("Falha ao gravar configuração: " + err.Error())
		return
	}

	// 4. Always launch RustDesk engine with --server attached to a Win32 Job Object
	// (handles both portable and installed-with-stopped-service machines without calling sc/PowerShell).
	postStatus("Iniciando sessão de suporte...")
	jobHandle = createKillOnCloseJob()
	cmd := exec.Command(exePath, "--server")
	cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true}
	if err := cmd.Start(); err != nil {
		postErr("Falha ao iniciar o RustDesk: " + err.Error())
		return
	}
	qsChildCmd = cmd
	assignProcessToJob(jobHandle, uint32(cmd.Process.Pid))

	// 5. Wait for RustDesk ID, enable Copy ID immediately, apply session password,
	// and poll /checkin until hbbs confirms live online presence.
	var foundID string
	for i := 0; i < 40; i++ {
		if id := getRustDeskID(exePath); id != "" {
			foundID = id
			break
		}
		time.Sleep(500 * time.Millisecond)
	}
	if foundID == "" {
		postStatus("RustDesk iniciado. Caso o ID não apareça, reabra este módulo.")
		return
	}

	stateMu.Lock()
	qsID = foundID
	stateMu.Unlock()
	_PostMessageW.Call(hwnd, wmQSReady, 0, 0)
	setPasswordQuick(exePath, sessionPwd)

	postStatus("Conectando ao servidor de suporte...")
	fallbackLaunched := false
	for attempt := 0; attempt < 15; attempt++ {
		if reportCheckin(apiBase, slug, foundID, meta.PasswordMode, sessionPwd) {
			postStatus("Online — pronto para atendimento!")
			return
		}
		if attempt == 3 && !fallbackLaunched {
			fallbackLaunched = true
			fb := exec.Command(exePath)
			fb.SysProcAttr = &syscall.SysProcAttr{HideWindow: true}
			if err := fb.Start(); err == nil {
				assignProcessToJob(jobHandle, uint32(fb.Process.Pid))
			}
		}
		time.Sleep(1500 * time.Millisecond)
	}
	postStatus("Aguardando conexão com o servidor (tente Modo Administrador).")
}

func fetchMeta(apiBase, slug string) (*moduleMeta, error) {
	client := &http.Client{Timeout: 15 * time.Second}
	resp, err := client.Get(apiBase + "/api/modules/" + slug + "/meta")
	if err != nil {
		return nil, err
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return nil, fmt.Errorf("HTTP %d", resp.StatusCode)
	}
	var m moduleMeta
	if err := json.NewDecoder(resp.Body).Decode(&m); err != nil {
		return nil, err
	}
	return &m, nil
}

func fetchBytes(url string, maxBytes int64) []byte {
	client := &http.Client{Timeout: 10 * time.Second}
	resp, err := client.Get(url)
	if err != nil {
		return nil
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return nil
	}
	data, err := io.ReadAll(io.LimitReader(resp.Body, maxBytes))
	if err != nil {
		return nil
	}
	return data
}

func downloadAtomic(url, dest string, progress func(int)) error {
	client := &http.Client{
		Transport: &http.Transport{
			ResponseHeaderTimeout: 30 * time.Second,
		},
	}
	resp, err := client.Get(url)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		return fmt.Errorf("HTTP %d", resp.StatusCode)
	}
	partPath := dest + ".part"
	f, err := os.Create(partPath)
	if err != nil {
		return err
	}
	fail := func(e error) error {
		_ = f.Close()
		_ = os.Remove(partPath)
		return e
	}
	total := resp.ContentLength
	var done int64
	lastPct := -1
	buf := make([]byte, 32*1024)
	for {
		n, rerr := resp.Body.Read(buf)
		if n > 0 {
			if _, werr := f.Write(buf[:n]); werr != nil {
				return fail(werr)
			}
			done += int64(n)
			if total > 0 {
				pct := int(float64(done) / float64(total) * 100)
				if pct > 100 {
					pct = 100
				}
				if pct != lastPct {
					lastPct = pct
					progress(pct)
				}
			}
		}
		if rerr == io.EOF {
			break
		}
		if rerr != nil {
			return fail(rerr)
		}
	}
	if done == 0 {
		return fail(fmt.Errorf("arquivo vazio"))
	}
	if total > 0 && done != total {
		return fail(fmt.Errorf("download incompleto (%d/%d bytes)", done, total))
	}
	if err := f.Sync(); err != nil {
		return fail(err)
	}
	if err := f.Close(); err != nil {
		_ = os.Remove(partPath)
		return err
	}
	_ = os.Remove(dest)
	if err := os.Rename(partPath, dest); err != nil {
		_ = os.Remove(partPath)
		return err
	}
	return nil
}

func runHiddenTimeout(exePath string, limit time.Duration, args ...string) error {
	ctx, cancel := context.WithTimeout(context.Background(), limit)
	defer cancel()
	cmd := exec.CommandContext(ctx, exePath, args...)
	cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true}
	return cmd.Run()
}

func setPasswordQuick(exePath, pwd string) {
	if strings.TrimSpace(pwd) == "" {
		return
	}
	for i := 0; i < 2; i++ {
		if err := runHiddenTimeout(exePath, 5*time.Second, "--password", pwd); err == nil {
			return
		}
		time.Sleep(400 * time.Millisecond)
	}
}

func getRustDeskID(exePath string) string {
	ctx, cancel := context.WithTimeout(context.Background(), 4*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, exePath, "--get-id")
	cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true}
	if out, err := cmd.Output(); err == nil {
		if id := digitsOnlyRe.FindString(string(out)); id != "" {
			return id
		}
	}
	if appData, err := os.UserConfigDir(); err == nil && appData != "" {
		if data, err := os.ReadFile(filepath.Join(appData, "RustDesk", "config", "RustDesk.toml")); err == nil {
			if m := tomlIDRe.FindSubmatch(data); len(m) == 2 {
				return string(m[1])
			}
		}
	}
	return ""
}

func reportCheckin(apiBase, slug, rustdeskID, passwordMode, sessionPwd string) bool {
	host, _ := os.Hostname()
	user := os.Getenv("USERNAME")
	body := map[string]string{
		"rustdesk_id": rustdeskID,
		"hostname":    host,
		"username":    user,
		"os":          "windows",
	}
	// TeamViewer Easy Access: only send ephemeral password when password_mode == "tenant"
	if passwordMode != "one_time" && sessionPwd != "" {
		body["session_password"] = sessionPwd
	}
	payload, err := json.Marshal(body)
	if err != nil {
		return false
	}
	req, err := http.NewRequest("POST", apiBase+"/api/modules/"+slug+"/checkin", bytes.NewReader(payload))
	if err != nil {
		return false
	}
	req.Header.Set("Content-Type", "application/json")
	client := &http.Client{Timeout: 10 * time.Second}
	resp, err := client.Do(req)
	if err != nil {
		return false
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return false
	}
	var out struct {
		HbbsOnline bool `json:"hbbs_online"`
	}
	if err := json.NewDecoder(resp.Body).Decode(&out); err != nil {
		return false
	}
	return out.HbbsOnline
}

func createKillOnCloseJob() windows.Handle {
	h, _, _ := _CreateJobObjectW.Call(0, 0)
	if h == 0 {
		return 0
	}
	var info jobObjectExtendedLimitInfoStruct
	info.BasicLimitInformation.LimitFlags = jobObjectLimitKillOnClose
	r, _, _ := _SetInformationJobObject.Call(
		h,
		jobObjectExtendedLimitInfo,
		uintptr(unsafe.Pointer(&info)),
		unsafe.Sizeof(info),
	)
	if r == 0 {
		_ = windows.CloseHandle(windows.Handle(h))
		return 0
	}
	return windows.Handle(h)
}

func assignProcessToJob(job windows.Handle, pid uint32) {
	if job == 0 || pid == 0 {
		return
	}
	proc, err := windows.OpenProcess(windows.PROCESS_SET_QUOTA|windows.PROCESS_TERMINATE, false, pid)
	if err != nil {
		return
	}
	defer windows.CloseHandle(proc)
	_AssignProcessToJobObject.Call(uintptr(job), uintptr(proc))
}

func cleanup() {
	if qsChildCmd != nil && qsChildCmd.Process != nil {
		_ = qsChildCmd.Process.Kill()
		qsChildCmd = nil
	}
	if jobHandle != 0 {
		_ = windows.CloseHandle(jobHandle)
		jobHandle = 0
	}
	for _, hf := range ctrlFonts {
		if hf != 0 {
			_DeleteObject.Call(hf)
		}
	}
	ctrlFonts = nil
	if cfgPath != "" {
		if hadCfg {
			_ = os.WriteFile(cfgPath, cfgBackup, 0644)
		} else {
			_ = os.Remove(cfgPath)
		}
		cfgPath = ""
	}
}

// ── UI Helpers ────────────────────────────────────────────────────────────────
func parseHexRGB(hex string, defR, defG, defB uint8) (uint8, uint8, uint8) {
	s := strings.TrimPrefix(strings.TrimSpace(hex), "#")
	if len(s) != 6 {
		return defR, defG, defB
	}
	r, e1 := strconv.ParseUint(s[0:2], 16, 8)
	g, e2 := strconv.ParseUint(s[2:4], 16, 8)
	b, e3 := strconv.ParseUint(s[4:6], 16, 8)
	if e1 != nil || e2 != nil || e3 != nil {
		return defR, defG, defB
	}
	return uint8(r), uint8(g), uint8(b)
}

func parseHexBGR(hex string, fallback uintptr) uintptr {
	s := strings.TrimPrefix(strings.TrimSpace(hex), "#")
	if len(s) != 6 {
		return fallback
	}
	r, e1 := strconv.ParseUint(s[0:2], 16, 8)
	g, e2 := strconv.ParseUint(s[2:4], 16, 8)
	b, e3 := strconv.ParseUint(s[4:6], 16, 8)
	if e1 != nil || e2 != nil || e3 != nil {
		return fallback
	}
	return uintptr(r) | (uintptr(g) << 8) | (uintptr(b) << 16)
}

func headerColors(hex string) (bgBGR, fgBGR, subBGR uintptr, r, g, b uint8) {
	r, g, b = parseHexRGB(hex, 15, 23, 42)
	bgBGR = uintptr(r) | (uintptr(g) << 8) | (uintptr(b) << 16)
	lum := 0.299*float64(r) + 0.587*float64(g) + 0.114*float64(b)
	if lum > 165 {
		return bgBGR, 0x002A170F, 0x008B7464, r, g, b
	}
	return bgBGR, 0x00FFFFFF, 0x00D8C8B8, r, g, b
}

func drawLogo(hdc uintptr, raw []byte, x, y, maxW, maxH int, bgR, bgG, bgB uint8) int {
	if len(raw) == 0 {
		return 0
	}
	if !logoReady || logoBgRGB != [3]uint8{bgR, bgG, bgB} {
		logoReady = true
		logoBgRGB = [3]uint8{bgR, bgG, bgB}
		logoBGRA = nil
		img, _, err := image.Decode(bytes.NewReader(raw))
		if err != nil {
			return 0
		}
		bounds := img.Bounds()
		sw, sh := bounds.Dx(), bounds.Dy()
		if sw <= 0 || sh <= 0 {
			return 0
		}
		scale := float64(maxW) / float64(sw)
		if hScale := float64(maxH) / float64(sh); hScale < scale {
			scale = hScale
		}
		dw := int(float64(sw) * scale)
		dh := int(float64(sh) * scale)
		if dw < 1 {
			dw = 1
		}
		if dh < 1 {
			dh = 1
		}
		buf := make([]byte, dw*dh*4)
		for py := 0; py < dh; py++ {
			sy := bounds.Min.Y + (py*sh)/dh
			for px := 0; px < dw; px++ {
				sx := bounds.Min.X + (px*sw)/dw
				cr, cg, cb, ca := img.At(sx, sy).RGBA()
				a := float64(ca) / 65535.0
				rr := uint8(float64(cr>>8)*a + float64(bgR)*(1.0-a))
				gg := uint8(float64(cg>>8)*a + float64(bgG)*(1.0-a))
				bb := uint8(float64(cb>>8)*a + float64(bgB)*(1.0-a))
				off := (py*dw + px) * 4
				buf[off+0] = bb
				buf[off+1] = gg
				buf[off+2] = rr
				buf[off+3] = 255
			}
		}
		logoBGRA = buf
		logoW = dw
		logoH = dh
	}
	if len(logoBGRA) == 0 {
		return 0
	}
	var bi bitmapInfo
	bi.BmiHeader = bitmapInfoHeader{
		BiSize:        uint32(unsafe.Sizeof(bitmapInfoHeader{})),
		BiWidth:       int32(logoW),
		BiHeight:      -int32(logoH),
		BiPlanes:      1,
		BiBitCount:    32,
		BiCompression: biRGB,
	}
	drawY := y + (maxH-logoH)/2
	_StretchDIBits.Call(
		hdc,
		uintptr(x), uintptr(drawY),
		uintptr(logoW), uintptr(logoH),
		0, 0,
		uintptr(logoW), uintptr(logoH),
		uintptr(unsafe.Pointer(&logoBGRA[0])),
		uintptr(unsafe.Pointer(&bi)),
		dibRGBColors,
		srcCopy,
	)
	return logoW
}

func drawTextW(hdc uintptr, x, y int, s string) {
	u := utf16.Encode([]rune(s))
	if len(u) == 0 {
		return
	}
	_TextOutW.Call(hdc, uintptr(x), uintptr(y), uintptr(unsafe.Pointer(&u[0])), uintptr(len(u)))
}

func createFont(sizePx int, weight int) uintptr {
	negH := -int32(dp(sizePx))
	face, _ := windows.UTF16PtrFromString("Segoe UI")
	h, _, _ := _CreateFontW.Call(
		uintptr(int(negH)), 0, 0, 0,
		uintptr(weight),
		0, 0, 0,
		1, // DEFAULT_CHARSET
		outTTPrecis,
		0,
		clearTypeQuality,
		ffSwiss,
		uintptr(unsafe.Pointer(face)),
	)
	return h
}

func setWinText(hwnd uintptr, s string) {
	p, _ := windows.UTF16PtrFromString(s)
	_SetWindowTextW.Call(hwnd, uintptr(unsafe.Pointer(p)))
}

func msgBox(owner uintptr, text, title string, flags uint32) {
	t, _ := windows.UTF16PtrFromString(text)
	tt, _ := windows.UTF16PtrFromString(title)
	_MessageBoxW.Call(owner, uintptr(unsafe.Pointer(t)), uintptr(unsafe.Pointer(tt)), uintptr(flags))
}

func copyToClipboard(hwnd uintptr, text string) {
	if text == "" {
		return
	}
	units := utf16.Encode([]rune(text + "\x00"))
	byteLen := uintptr(len(units) * 2)
	r, _, _ := _OpenClipboard.Call(hwnd)
	if r == 0 {
		return
	}
	defer _CloseClipboard.Call()
	_EmptyClipboard.Call()
	hMem, _, _ := _GlobalAlloc.Call(gmemMoveable, byteLen)
	if hMem == 0 {
		return
	}
	ptr, _, _ := _GlobalLock.Call(hMem)
	if ptr == 0 {
		return
	}
	copy(unsafe.Slice((*uint16)(unsafe.Pointer(ptr)), len(units)), units)
	_GlobalUnlock.Call(hMem)
	_SetClipboardData.Call(cfUnicodeText, hMem)
}

func formatRustDeskID(id string) string {
	clean := strings.TrimSpace(id)
	if len(clean) == 9 {
		return clean[0:3] + " " + clean[3:6] + " " + clean[6:9]
	}
	if len(clean) == 10 {
		return clean[0:3] + " " + clean[3:6] + " " + clean[6:10]
	}
	return clean
}

func generatePassword(length int) string {
	const alphabet = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789"
	out := make([]byte, length)
	max := big.NewInt(int64(len(alphabet)))
	for i := 0; i < length; i++ {
		n, err := rand.Int(rand.Reader, max)
		if err != nil {
			out[i] = alphabet[i%len(alphabet)]
			continue
		}
		out[i] = alphabet[n.Int64()]
	}
	return string(out)
}

func relaunchAsAdmin() {
	exe, _ := os.Executable()
	verb, _ := windows.UTF16PtrFromString("runas")
	file, _ := windows.UTF16PtrFromString(exe)
	var argsPtr uintptr
	if len(os.Args) > 1 {
		p, _ := windows.UTF16PtrFromString(strings.Join(os.Args[1:], " "))
		argsPtr = uintptr(unsafe.Pointer(p))
	}
	_ShellExecuteW.Call(0, uintptr(unsafe.Pointer(verb)), uintptr(unsafe.Pointer(file)), argsPtr, 0, swShow)
}
