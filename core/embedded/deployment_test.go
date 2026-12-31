package main

import (
	"context"
	"crypto/tls"
	"encoding/pem"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"

	"github.com/coder/websocket"
	"golang.org/x/net/http2"
	"google.golang.org/grpc"
	"google.golang.org/grpc/health"
	healthpb "google.golang.org/grpc/health/grpc_health_v1"
)

// Exercise a real HTTP/2 RPC through a platform's TLS WebSocket upgrade,
// including the deployment's private CA on the inner connection.
func TestDeploymentTunnel(t *testing.T) {
	server := grpc.NewServer()
	healthpb.RegisterHealthServer(server, health.NewServer())
	defer server.Stop()
	gateway := httptest.NewUnstartedServer(nil)
	gateway.Config.Handler = http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Origin") != "" || r.Header.Get("Authorization") != "" {
			t.Error("unexpected upgrade headers")
			return
		}
		ws, err := websocket.Accept(w, r, &websocket.AcceptOptions{Subprotocols: []string{"supertag.tls"}})
		if err != nil {
			t.Error(err)
			return
		}
		defer ws.CloseNow()
		conn := tls.Server(websocket.NetConn(r.Context(), ws, websocket.MessageBinary),
			&tls.Config{Certificates: gateway.TLS.Certificates, NextProtos: []string{"h2"}})
		if err := conn.Handshake(); err != nil {
			t.Error(err)
			return
		}
		(&http2.Server{}).ServeConn(conn, &http2.ServeConnOpts{Handler: server})
	})
	gateway.StartTLS()
	defer gateway.Close()
	cfg := pairing{Endpoint: gateway.URL, Root: string(pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: gateway.Certificate().Raw}))}
	addr, inner, err := nativeTLS(cfg)
	if err != nil {
		t.Fatal(err)
	}
	cc, err := deploymentConnection(cfg, addr, inner)
	if err != nil {
		t.Fatal(err)
	}
	defer cc.Close()
	ctx, cancel := context.WithTimeout(context.Background(), 8*time.Second)
	defer cancel()
	got, err := healthpb.NewHealthClient(cc).Check(ctx, &healthpb.HealthCheckRequest{})
	if err != nil || got.GetStatus() != healthpb.HealthCheckResponse_SERVING {
		t.Fatal(err)
	}
}
