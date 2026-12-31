package main

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
)

func TestLocalOnly(t *testing.T) {
	var leaked atomic.Bool
	trap := httptest.NewServer(http.HandlerFunc(func(http.ResponseWriter, *http.Request) { leaked.Store(true) }))
	defer trap.Close()
	t.Setenv("HTTP_PROXY", trap.URL)
	var calls atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		var body struct {
			Model    string
			Messages []struct{ Content string }
		}
		if r.Method != "POST" || r.URL.Path != "/v1/chat/completions" || r.Header.Get("Authorization") != "" || r.Header.Get("Cookie") != "" ||
			json.NewDecoder(r.Body).Decode(&body) != nil || body.Model != "device" || len(body.Messages) != 1 || body.Messages[0].Content != "secret" {
			t.Error("unexpected request")
			return
		}
		switch calls.Add(1) {
		case 1:
			fmt.Fprint(w, `{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"text"}}]}`)
		case 2:
			http.Redirect(w, r, trap.URL, 307)
		case 3:
			fmt.Fprint(w, `{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"secret","tool_calls":[{}]}}]}`)
		case 4:
			fmt.Fprint(w, `{"choices":[{"finish_reason":"length","message":{"role":"assistant","content":"secret"}}]}`)
		case 5:
			http.Error(w, "secret", 503)
		case 6:
			fmt.Fprint(w, strings.Repeat("x", 1<<20+1))
		}
	}))
	defer server.Close()
	m := localModel{Port: server.Listener.Addr().(*net.TCPAddr).Port, Model: "device", MaxTokens: 64}
	for i := 1; i <= 6; i++ {
		out, err := m.complete(context.Background(), "secret")
		if i == 1 {
			if out != "text" || err != nil {
				t.Fatal(err)
			}
		} else if out != "" || err == nil || strings.Contains(err.Error(), "secret") {
			t.Fatal("unsafe result", i)
		}
	}
	if leaked.Load() || calls.Load() != 6 {
		t.Fatal("redirect, proxy or retry")
	}
}

func TestManagedPairing(t *testing.T) {
	for _, origin := range []string{"http://local", "https://a@example.org", "https://example.org/path", "https://example.org?q", "https://example.org#x"} {
		if _, _, err := nativeTLS(pairing{Endpoint: origin}); err == nil {
			t.Fatal("accepted", origin)
		}
	}
	if (*availability)(nil).ready() || (&availability{Active: true, ThermalOK: true, ModelReady: true}).ready() {
		t.Fatal("missing power check")
	}
	p := filepath.Join(t.TempDir(), "pair")
	h := &host{inputs: []string{"sample"}, outputs: []string{"label"}, file: p + ".journal", state: journal{Binding: "other", Credential: "private", Operation: "op"}}
	if err := h.save(); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(p, []byte(`{"Name":"dev","Enrollment":"key","Kind":"phone","Tag":"one","Label":"device:phone","Endpoint":"https://other"}`), 0600); err != nil {
		t.Fatal(err)
	}
	if err := h.connect(p); err == nil || err.Error() != "unreadable journal" {
		t.Fatal("reused foreign enrollment", err)
	}
}
