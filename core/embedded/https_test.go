package main

import (
	"encoding/pem"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
)

func TestDeviceGrantStaysOnOrigin(t *testing.T) {
	var leaked atomic.Bool
	target := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { leaked.Store(true) }))
	defer target.Close()
	origin := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("X-Device-Grant") == "" {
			t.Error("missing device header")
		}
		http.Redirect(w, r, target.URL, 307)
	}))
	defer origin.Close()
	grant := strings.Repeat("d", 64)
	root := string(pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: origin.Certificate().Raw}))
	c, err := hostedClient(pairing{Endpoint: origin.URL, TransportToken: grant, Root: root})
	if err != nil {
		t.Fatal(err)
	}
	defer c.CloseIdleConnections()
	req, _ := http.NewRequest("POST", origin.URL+"/host/WorkerHost/ReportHost", nil)
	req.Header.Set("X-Device-Grant", grant)
	resp, err := c.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != 307 || leaked.Load() {
		t.Fatal("followed grant redirect")
	}
	for _, u := range []string{"http://localhost", "https://a@b", "https://a/b", "https://a?token=1", "https://a#hash"} {
		if _, e := hostedClient(pairing{Endpoint: u, TransportToken: grant}); e == nil {
			t.Error("accepted invalid origin", u)
		}
	}
	if _, e := hostedClient(pairing{Endpoint: origin.URL, TransportToken: "short"}); e == nil {
		t.Error("accepted short grant")
	}
}
