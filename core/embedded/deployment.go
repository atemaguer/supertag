package main

import (
	"context"
	"crypto/tls"
	"crypto/x509"
	"errors"
	"net"
	"net/http"
	"time"

	"github.com/coder/websocket"
	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"
)

// Match the Gateway SDK's secure WebSocket tunnel and direct TLS transports.
// gRPC sees a byte stream only after the dialer authenticated the deployment.
func deploymentConnection(cfg pairing, addr string, inner *tls.Config) (*grpc.ClientConn, error) {
	outer := &tls.Config{MinVersion: tls.VersionTLS12, ServerName: inner.ServerName}
	protocols := []string{"supertag.tls", "supertag.plain"}
	if cfg.Root != "" {
		roots, err := x509.SystemCertPool()
		if err != nil {
			return nil, errors.New("system roots unavailable")
		}
		roots.AppendCertsFromPEM([]byte(cfg.Root))
		outer.RootCAs = roots
		protocols = protocols[:1]
	}
	client := &http.Client{Transport: &http.Transport{TLSClientConfig: outer, DisableKeepAlives: true},
		CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	dial := func(ctx context.Context, _ string) (net.Conn, error) {
		ctx, cancel := context.WithTimeout(ctx, 12*time.Second)
		defer cancel()
		ws, resp, err := websocket.Dial(ctx, cfg.Endpoint+"/", &websocket.DialOptions{HTTPClient: client, Subprotocols: protocols})
		if resp != nil && resp.StatusCode >= 300 && resp.StatusCode < 400 {
			return nil, errors.New("refused tunnel redirect")
		}
		var raw net.Conn
		if err == nil {
			raw = websocket.NetConn(context.Background(), ws, websocket.MessageBinary)
			ws.SetReadLimit(256 * 1024)
			switch ws.Subprotocol() {
			case "supertag.plain":
				if cfg.Root == "" {
					return raw, nil
				}
			case "supertag.tls":
			default:
				ws.CloseNow()
				return nil, errors.New("unknown deployment tunnel")
			}
			if ws.Subprotocol() != "supertag.tls" {
				ws.CloseNow()
				return nil, errors.New("deployment TLS required")
			}
		} else {
			// HTTP/2-only servers do not speak HTTP/1.1 Upgrade. The fallback
			// always authenticates the original host and never sends a plaintext RPC.
			raw, err = (&net.Dialer{}).DialContext(ctx, "tcp", addr)
			if err != nil {
				return nil, err
			}
		}
		config := inner.Clone()
		config.NextProtos = []string{"h2"}
		secure := tls.Client(raw, config)
		if err = secure.HandshakeContext(ctx); err != nil || secure.ConnectionState().NegotiatedProtocol != "h2" {
			raw.Close()
			return nil, errors.New("deployment TLS failed")
		}
		return secure, nil
	}
	return grpc.NewClient("passthrough:///"+addr, grpc.WithContextDialer(dial), grpc.WithTransportCredentials(insecure.NewCredentials()))
}
