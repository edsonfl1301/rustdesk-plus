package main

import (
	"bytes"
	"context"
	"crypto/rand"
	_ "embed"
	"encoding/base64"
	"encoding/json"
	"image"
	_ "image/png"
	"math/big"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"syscall"
	"time"
	"unicode/utf16"
	"unsafe"
)

// ── Branding build-time flags (Base64 for UTF-8 safety in -ldflags) ───────────
var (
	moduleMode         = "host" // "host" | "quicksupport"
	moduleSlug         = ""
	brandTitleB64      = ""
	brandWelcomeB64    = ""
	brandCompanyB64    = ""
	brandSupportURLB64 = ""
	headerColorHex     = "#0F172A"
	accentColorHex     = "#2563EB"
	passwordMode       = "tenant" // "tenant" | "one_time"
)

//go:embed logo.png
var embeddedLogo []byte

const rustdeskFallbackDownload = "https://github.com/rustdesk/rustdesk/releases/download/1.4.9/rustdesk-1.4.9-x86_64.exe"

var (
	_StretchDIBits     = gdi32.NewProc("StretchDIBits")
	_OpenClipboard     = user32.NewProc("OpenClipboard")
	_EmptyClipboard    = user32.NewProc("EmptyClipboard")
	_SetClipboardData  = user32.NewProc("SetClipboardData")
	_CloseClipboard    = user32.NewProc("CloseClipboard")
	_GlobalAlloc       = kernel32.NewProc("GlobalAlloc")
	_GlobalLock        = kernel32.NewProc("GlobalLock")
	_GlobalUnlock      = kernel32.NewProc("GlobalUnlock")
	digitsOnlyRe       = regexp.MustCompile(`\b(\d{6,15})\b`)
	tomlIDRe           = regexp.MustCompile(`(?m)^\s*id\s*=\s*['"]?(\d{6,15})['"]?\s*$`)
	cachedLogoBGRA     []byte
	cachedLogoW        int
	cachedLogoH        int
	cachedLogoComputed bool
	cachedLogoBgRGB    [3]uint8
)

const (
	cfUnicodeText  = 13
	gmemMoveable   = 0x0002
	dibRGBColors   = 0
	srcCopy        = 0x00CC0020
	biRGB          = 0
)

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

func decodeB64(encoded, fallback string) string {
	s := strings.TrimSpace(encoded)
	if s == "" {
		return fallback
	}
	raw, err := base64.StdEncoding.DecodeString(s)
	if err != nil {
		return fallback
	}
	out := strings.TrimSpace(string(raw))
	if out == "" {
		return fallback
	}
	return out
}

func brandTitle(fallback string) string {
	return decodeB64(brandTitleB64, fallback)
}

func brandWelcome(fallback string) string {
	return decodeB64(brandWelcomeB64, fallback)
}

func brandCompany(fallback string) string {
	return decodeB64(brandCompanyB64, fallback)
}

func brandSupportURL() string {
	return decodeB64(brandSupportURLB64, "")
}

func hexToRGB(hex string) (uint8, uint8, uint8, bool) {
	c := strings.TrimPrefix(strings.TrimSpace(hex), "#")
	if len(c) != 6 {
		return 0, 0, 0, false
	}
	v, err := strconv.ParseUint(c, 16, 32)
	if err != nil {
		return 0, 0, 0, false
	}
	return uint8((v >> 16) & 0xFF), uint8((v >> 8) & 0xFF), uint8(v & 0xFF), true
}

func parseHexBGR(hex string, fallback uint32) uint32 {
	r, g, b, ok := hexToRGB(hex)
	if !ok {
		return fallback
	}
	return uint32(r) | (uint32(g) << 8) | (uint32(b) << 16)
}

func isDarkRGB(r, g, b uint8) bool {
	// Perceived luminance formula
	lum := 0.299*float64(r) + 0.587*float64(g) + 0.114*float64(b)
	return lum < 145
}

func headerColors() (bgBGR uintptr, fgBGR uintptr, subBGR uintptr, r uint8, g uint8, b uint8) {
	var ok bool
	r, g, b, ok = hexToRGB(headerColorHex)
	if !ok {
		r, g, b = 0x0F, 0x17, 0x2A
	}
	bgBGR = uintptr(parseHexBGR(headerColorHex, clrHeaderBg))
	if isDarkRGB(r, g, b) {
		fgBGR = clrWhite
		subBGR = 0x00D5C8BE // light slate
	} else {
		fgBGR = 0x002A170F // slate-900
		subBGR = 0x00645547 // slate-600
	}
	return
}

func accentColorBGR() uintptr {
	return uintptr(parseHexBGR(accentColorHex, clrAccent))
}

func drawTextW(hdc uintptr, x, y int, text string) {
	if text == "" {
		return
	}
	units := utf16.Encode([]rune(text))
	if len(units) == 0 {
		return
	}
	_TextOutW.Call(hdc, uintptr(x), uintptr(y), uintptr(unsafe.Pointer(&units[0])), uintptr(len(units)))
}

// drawEmbeddedLogo decodes embeddedLogo (PNG), alpha-blends it onto bgRGB, and draws
// it with aspect ratio preserved inside maxW×maxH. Returns the drawn width (0 if none).
func drawEmbeddedLogo(hdc uintptr, x, y, maxW, maxH int, bgR, bgG, bgB uint8) int {
	if len(embeddedLogo) == 0 {
		return 0
	}
	rgb := [3]uint8{bgR, bgG, bgB}
	if !cachedLogoComputed || cachedLogoBgRGB != rgb {
		cachedLogoComputed = true
		cachedLogoBgRGB = rgb
		cachedLogoBGRA = nil
		cachedLogoW = 0
		cachedLogoH = 0

		img, _, err := image.Decode(bytes.NewReader(embeddedLogo))
		if err != nil {
			return 0
		}
		bounds := img.Bounds()
		sw, sh := bounds.Dx(), bounds.Dy()
		if sw <= 0 || sh <= 0 {
			return 0
		}
		scale := float64(maxW) / float64(sw)
		if fy := float64(maxH) / float64(sh); fy < scale {
			scale = fy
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
		for dy := 0; dy < dh; dy++ {
			sy := bounds.Min.Y + (dy*sh)/dh
			for dx := 0; dx < dw; dx++ {
				sx := bounds.Min.X + (dx*sw)/dw
				cr, cg, cb, ca := img.At(sx, sy).RGBA()
				a := float64(ca) / 65535.0
				rr := uint8((float64(cr)/257.0)*a + float64(bgR)*(1.0-a))
				gg := uint8((float64(cg)/257.0)*a + float64(bgG)*(1.0-a))
				bb := uint8((float64(cb)/257.0)*a + float64(bgB)*(1.0-a))
				idx := (dy*dw + dx) * 4
				buf[idx] = bb
				buf[idx+1] = gg
				buf[idx+2] = rr
				buf[idx+3] = 0xFF
			}
		}
		cachedLogoBGRA = buf
		cachedLogoW = dw
		cachedLogoH = dh
	}
	if len(cachedLogoBGRA) == 0 || cachedLogoW == 0 || cachedLogoH == 0 {
		return 0
	}

	var bi bitmapInfo
	bi.BmiHeader.BiSize = uint32(unsafe.Sizeof(bi.BmiHeader))
	bi.BmiHeader.BiWidth = int32(cachedLogoW)
	bi.BmiHeader.BiHeight = -int32(cachedLogoH) // top-down
	bi.BmiHeader.BiPlanes = 1
	bi.BmiHeader.BiBitCount = 32
	bi.BmiHeader.BiCompression = biRGB

	drawY := y + (maxH-cachedLogoH)/2
	_StretchDIBits.Call(
		hdc,
		uintptr(x), uintptr(drawY),
		uintptr(cachedLogoW), uintptr(cachedLogoH),
		0, 0,
		uintptr(cachedLogoW), uintptr(cachedLogoH),
		uintptr(unsafe.Pointer(&cachedLogoBGRA[0])),
		uintptr(unsafe.Pointer(&bi)),
		dibRGBColors,
		srcCopy,
	)
	return cachedLogoW
}

func resolveRustDeskDownloadURL() string {
	if strings.TrimSpace(apiURL) != "" {
		return strings.TrimRight(apiURL, "/") + "/downloads/rustdesk-latest.exe"
	}
	return rustdeskFallbackDownload
}

func downloadRustDeskWithFallback(dest string, onProgress func(int)) error {
	primary := resolveRustDeskDownloadURL()
	err := downloadWithProgress(primary, dest, onProgress)
	if err == nil {
		return nil
	}
	if primary != rustdeskFallbackDownload {
		return downloadWithProgress(rustdeskFallbackDownload, dest, onProgress)
	}
	return err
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

	var candidates []string
	if appData, err := os.UserConfigDir(); err == nil && appData != "" {
		candidates = append(candidates, filepath.Join(appData, "RustDesk", "config", "RustDesk.toml"))
	}
	candidates = append(candidates,
		`C:\Windows\ServiceProfiles\LocalService\AppData\Roaming\RustDesk\config\RustDesk.toml`,
		`C:\Windows\System32\config\systemprofile\AppData\Roaming\RustDesk\config\RustDesk.toml`,
	)
	for _, path := range candidates {
		data, err := os.ReadFile(path)
		if err != nil {
			continue
		}
		if m := tomlIDRe.FindSubmatch(data); len(m) == 2 {
			return string(m[1])
		}
	}
	return ""
}

func setRustDeskPasswordQuick(exePath, password string) {
	if strings.TrimSpace(password) == "" {
		return
	}
	for i := 0; i < 2; i++ {
		ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		cmd := exec.CommandContext(ctx, exePath, "--password", password)
		cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true}
		_, err := cmd.CombinedOutput()
		cancel()
		if err == nil {
			return
		}
		time.Sleep(500 * time.Millisecond)
	}
}

func reportModuleCheckin(rustdeskID string) {
	if strings.TrimSpace(apiURL) == "" || strings.TrimSpace(moduleSlug) == "" || rustdeskID == "" {
		return
	}
	host, _ := os.Hostname()
	user := os.Getenv("USERNAME")
	payload, err := json.Marshal(map[string]string{
		"rustdesk_id": rustdeskID,
		"hostname":    host,
		"username":    user,
		"os":          "windows",
	})
	if err != nil {
		return
	}
	url := strings.TrimRight(apiURL, "/") + "/api/modules/" + moduleSlug + "/checkin"
	req, err := http.NewRequest("POST", url, bytes.NewReader(payload))
	if err != nil {
		return
	}
	req.Header.Set("Content-Type", "application/json")
	hc := &http.Client{Timeout: 10 * time.Second}
	resp, err := hc.Do(req)
	if err == nil {
		resp.Body.Close()
	}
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
	dst := unsafe.Slice((*uint16)(unsafe.Pointer(ptr)), len(units))
	copy(dst, units)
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

func generateSessionPassword(length int) string {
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

func isSilentMode() bool {
	for _, arg := range os.Args[1:] {
		if strings.EqualFold(arg, "--silent") || strings.EqualFold(arg, "/silent") || strings.EqualFold(arg, "-silent") {
			return true
		}
	}
	return false
}
