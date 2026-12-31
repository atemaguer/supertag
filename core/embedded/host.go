// Package main builds a foreground, single-slot, pure inference Worklet as a C archive.
// The embedding app owns the model. Only a configured opaque handle crosses into it.
package main

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"crypto/tls"
	"crypto/x509"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials"
	"google.golang.org/grpc/metadata"
	"google.golang.org/grpc/status"
	"net"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	pb "supertag.local/embedded/wire"
	"time"
)

type pairing struct {
	Kind                                                           string
	TransportToken                                                 string
	Endpoint, Root, Certificate, Key, Enrollment, Name, Tag, Label string
	Expires                                                        int64
}
type journal struct {
	Binding               string
	Credential, Operation string
	Joined                bool
	Pending               *pb.InspectAttemptRequest
}
type host struct {
	initial         *availability
	paused          bool
	local           *localModel
	http            *http.Client
	cfg             pairing
	file            string
	state           journal
	c               *grpc.ClientConn
	generation, seq uint64
	inputs, outputs []string
}

func nonce() string {
	var b [32]byte
	if _, err := rand.Read(b[:]); err != nil {
		panic("randomness unavailable")
	}
	return hex.EncodeToString(b[:])
}

const worker = "WorkerHost/"

func (h *host) invoke(method string, req, res any) error {
	if !h.persistent() && time.Now().Unix() >= h.cfg.Expires {
		return errors.New("pairing expired")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	if method != "ProtocolNegotiation/Negotiate" {
		token := h.state.Credential
		if method == "Enrollments/Enroll" {
			token = h.cfg.Enrollment
		}
		md := metadata.Pairs("authorization", "Bearer "+token, "x-supertag-protocol", "11")
		if h.generation != 0 {
			md.Set("x-supertag-host-generation", strconv.FormatUint(h.generation, 10))
		}
		ctx = metadata.NewOutgoingContext(ctx, md)
	}
	if h.http != nil {
		return h.remote(ctx, method, req, res)
	}
	if err := h.c.Invoke(ctx, "/supertag.runtime.v2."+method, req, res); err != nil {
		return fmt.Errorf("%s %s", method, status.Code(err))
	}
	return nil
}
func (h *host) save() error {
	b, err := json.Marshal(h.state)
	if err != nil {
		return err
	}
	tmp, err := os.CreateTemp(filepath.Dir(h.file), ".journal-*")
	if err != nil {
		return err
	}
	defer os.Remove(tmp.Name())
	_, err = tmp.Write(b)
	if err == nil {
		err = tmp.Sync()
	}
	closeErr := tmp.Close()
	if err != nil {
		return err
	}
	if closeErr != nil {
		return closeErr
	}
	return os.Rename(tmp.Name(), h.file)
}

func nativeTLS(cfg pairing) (string, *tls.Config, error) {
	u, err := url.Parse(cfg.Endpoint)
	if err != nil || u.Scheme != "https" || u.Hostname() == "" || u.User != nil || cfg.Endpoint != "https://"+u.Host || cfg.Certificate != "" || cfg.Key != "" || strings.Contains(u.Host, "%") {
		return "", nil, errors.New("invalid control plane origin")
	}
	port := u.Port()
	if port == "" {
		port = "443"
	}
	t := &tls.Config{ServerName: u.Hostname(), MinVersion: tls.VersionTLS12}
	if cfg.Root != "" {
		t.RootCAs = x509.NewCertPool()
		if !t.RootCAs.AppendCertsFromPEM([]byte(cfg.Root)) {
			return "", nil, errors.New("invalid deployment CA")
		}
	}
	return net.JoinHostPort(u.Hostname(), port), t, nil
}

// Persistent enrollment is only supported on a scoped, TLS deployment.
// Bootstrap expiry and revocation are enforced by the Control Plane.
func (h *host) persistent() bool {
	return h.cfg.Expires == 0 && h.cfg.Kind != "" && h.cfg.TransportToken == "" && strings.HasPrefix(h.cfg.Endpoint, "https://")
}

var handle = regexp.MustCompile(`^[A-Za-z0-9_-]{1,96}$`)

func safeCodes(codes []string) bool {
	if len(codes) == 0 || len(codes) > 1024 {
		return false
	}
	for _, code := range codes {
		if !handle.MatchString(code) {
			return false
		}
	}
	return true
}

func (h *host) connect(path string) error {
	raw, err := os.ReadFile(path)
	if err != nil || json.Unmarshal(raw, &h.cfg) != nil {
		return errors.New("invalid pairing")
	}
	cfg := h.cfg
	if cfg.Name == "" || cfg.Label == "" || cfg.Tag == "" || cfg.Enrollment == "" {
		return errors.New("missing device scope")
	}
	if cfg.Kind != "" && cfg.Kind != "phone" && cfg.Kind != "desktop" {
		return errors.New("unknown device kind")
	}
	if cfg.Kind != "" && cfg.Label != "device:"+cfg.Kind {
		return errors.New("device placement mismatch")
	}
	if cfg.Kind != "" {
		if !safeCodes(h.inputs) || !safeCodes(h.outputs) {
			return errors.New("invalid device handles or results")
		}
		h.paused = !h.initial.ready()
	}
	// Never present an enrolled credential to a replacement endpoint, even
	// if another pairing was imported over the same file.
	binding := fmt.Sprintf("%x", sha256.Sum256(raw))
	h.file = path + ".journal"
	if b, err := os.ReadFile(h.file); err == nil {
		if json.Unmarshal(b, &h.state) != nil || h.state.Binding != binding || h.state.Credential == "" || h.state.Operation == "" {
			return errors.New("unreadable journal")
		}
	} else if os.IsNotExist(err) {
		h.state = journal{Binding: binding, Credential: "stcr_" + nonce(), Operation: nonce()}
		if err = h.save(); err != nil {
			return err
		}
	} else {
		return err
	}
	if cfg.TransportToken != "" {
		h.http, err = hostedClient(cfg)
		if err != nil {
			return err
		}
	} else if strings.HasPrefix(cfg.Endpoint, "https://") {
		// Deployment-native gRPC with system trust or the deployment's own CA.
		endpoint, config, err := nativeTLS(cfg)
		if err != nil {
			return err
		}
		h.c, err = deploymentConnection(cfg, endpoint, config)
		if err != nil {
			return errors.New("invalid control plane")
		}
	} else {
		addr, _, err := net.SplitHostPort(cfg.Endpoint)
		if err != nil || net.ParseIP(addr) == nil || cfg.Name == "" || cfg.Label == "" || cfg.Tag == "" || cfg.Enrollment == "" {
			return errors.New("invalid endpoint or scope")
		}
		pool := x509.NewCertPool()
		if !pool.AppendCertsFromPEM([]byte(cfg.Root)) {
			return errors.New("invalid authority")
		}
		cert, err := tls.X509KeyPair([]byte(cfg.Certificate), []byte(cfg.Key))
		if err != nil {
			return errors.New("invalid device certificate")
		}
		h.c, err = grpc.NewClient("passthrough:///"+cfg.Endpoint, grpc.WithTransportCredentials(credentials.NewTLS(&tls.Config{
			MinVersion: tls.VersionTLS13, ServerName: addr, RootCAs: pool, Certificates: []tls.Certificate{cert}})))
		if err != nil {
			return err
		}
	}
	var n pb.NegotiateProtocolResponse
	if err = h.invoke("ProtocolNegotiation/Negotiate", &pb.NegotiateProtocolRequest{Role: pb.ServiceRole_SERVICE_ROLE_WORKER_HOST, ProtocolVersions: []uint32{11}, Protocol: "0.4.3", BuildVersion: "embedded"}, &n); err != nil {
		return err
	}
	if n.ProtocolVersion != 11 || n.Role != pb.ServiceRole_SERVICE_ROLE_CONTROL_PLANE {
		return errors.New("incompatible control plane")
	}
	if !h.state.Joined {
		d := sha256.Sum256([]byte(h.state.Credential))
		var enrollment pb.Enrollment
		if err = h.invoke("Enrollments/Enroll", &pb.EnrollRequest{Role: pb.PrincipalRole_PRINCIPAL_ROLE_HOST, Name: cfg.Name, OperationId: h.state.Operation, TokenDigest: d[:]}, &enrollment); err != nil {
			return err
		}
		if enrollment.Principal != "host:"+cfg.Name || enrollment.RevokedAtMs != nil {
			return errors.New("unexpected host")
		}
		h.state.Joined = true
		if err = h.save(); err != nil {
			return err
		}
	}
	var record pb.HostRecord
	if err = h.invoke(worker+"RegisterHost", &pb.RegisterHostRequest{IncarnationId: nonce()}, &record); err != nil {
		return err
	}
	if record.Generation == 0 || record.Revoked {
		return errors.New("invalid host generation")
	}
	h.generation = record.Generation
	report, err := h.report(false)
	if err != nil {
		return err
	}
	// Only retry pure inference after the exclusive app released the old slot.
	for _, u := range report.UncertainAttempts {
		a := h.state.Pending
		if a == nil || a.RunId != u.RunId || a.AttemptId != u.AttemptId {
			return errors.New("unrecognized interrupted attempt")
		}
		var decision pb.AttemptResolution
		if err = h.invoke(worker+"ReclaimAttempt", &pb.ReclaimAttemptRequest{Attempt: a, Evidence: "Exclusive embedded slot reopened. No previous result can be published. No external tools or writes."}, &decision); err != nil {
			return err
		}
		if decision.Decision != pb.AttemptDecision_ATTEMPT_DECISION_RETRY {
			return errors.New("no safe retry")
		}
	}
	h.state.Pending = nil
	if err = h.save(); err != nil {
		return err
	}
	_, err = h.report(!h.paused)
	return err
}

func (h *host) report(ready bool) (*pb.WorkerHostStatus, error) {
	h.seq++
	req := &pb.ReportHostRequest{Sequence: h.seq, Capacity: 1, AvailableSlots: 1, Readiness: pb.HostReadiness_HOST_READINESS_READY, Labels: []string{h.cfg.Label}, ExecutionProfile: &pb.HarnessExecutionProfile{}}
	if !ready || h.paused {
		req.AvailableSlots = 0
		req.Readiness = pb.HostReadiness_HOST_READINESS_SUPPRESSED
		req.Reason = pb.HostReadinessReason_HOST_READINESS_REASON_STOPPING
	}
	var r pb.WorkerHostStatus
	err := h.invoke(worker+"ReportHost", req, &r)
	if err == nil && h.cfg.Kind != "" && (r.HostId != h.cfg.Name || r.AllTags || len(r.TagIds) != 1 || r.TagIds[0] != h.cfg.Tag || len(r.WorkSessionTagIds) > 0) {
		return nil, errors.New("unexpected host permissions")
	}
	return &r, err
}

func (h *host) accepts(a *pb.Assignment) bool {
	r := a.GetRun()
	return r != nil && r.TagId == h.cfg.Tag && r.HarnessKind == 0 && len(r.AllowedActions) == 0 &&
		a.NativeMemory == nil && a.Volume == nil && r.Workspace == nil && r.ProjectContext == nil &&
		len(a.Joined) == 0 && len(r.InputArtifacts) == 0 && slices.Contains(h.inputs, r.Prompt)
}

func (h *host) next() (string, error) {
	if h.state.Pending != nil {
		return "", errors.New("slot occupied")
	}
	if h.paused {
		return "", errors.New("device paused")
	}
	if _, err := h.report(true); err != nil {
		return "", err
	}
	var offer pb.ClaimRunResponse
	// Mobile connections can disappear during a long poll. Keep each hosted
	// request short. Only a confirmed empty claim permits another operation.
	wait, polls := uint32(8000), 1
	if h.http != nil {
		wait, polls = 1000, 9
	}
	for i := 0; i < polls; i++ {
		if err := h.invoke(worker+"ClaimRun", &pb.ClaimRunRequest{OperationId: nonce(), WaitMs: wait, ExecutionProfile: &pb.HarnessExecutionProfile{}}, &offer); err != nil {
			return "", err
		}
		if offer.Assignment != nil {
			break
		}
	}
	a := offer.Assignment
	if a == nil {
		return "", nil
	}
	if !h.accepts(a) {
		return "", errors.New("out of scope assignment")
	}
	h.state.Pending = &pb.InspectAttemptRequest{RunId: a.Run.RunId, AttemptId: a.AttemptId, LeaseToken: a.LeaseToken}
	if err := h.save(); err != nil {
		return "", err
	}
	if err := h.invoke(worker+"StartRun", &pb.StartRunRequest{RunId: a.Run.RunId, AttemptId: a.AttemptId, LeaseToken: a.LeaseToken}, &pb.StartRunResponse{}); err != nil {
		return "", err
	}
	return a.Run.Prompt, nil
}

func (h *host) renew() error {
	a := h.state.Pending
	if a == nil {
		return errors.New("no attempt")
	}
	var auth pb.AttemptAuthority
	if err := h.invoke(worker+"RenewAttempt", a, &auth); err != nil {
		return err
	}
	if auth.ValidForMs <= 0 || auth.Run.GetAttemptId() != a.AttemptId || auth.Run.GetRunId() != a.RunId {
		return errors.New("lost authority")
	}
	return nil
}

func (h *host) finish(value string) error {
	a := h.state.Pending
	if a == nil || !slices.Contains(h.outputs, value) {
		return errors.New("no attempt or disallowed output")
	}
	if err := h.renew(); err != nil {
		return err
	}
	req := &pb.FinishRunRequest{RunId: a.RunId, AttemptId: a.AttemptId, LeaseToken: a.LeaseToken, Succeeded: true, Result: value}
	var done pb.Run
	if err := h.invoke(worker+"FinishRun", req, &done); err != nil {
		return err
	}
	if done.RunId != a.RunId || done.State != pb.RunState_RUN_STATE_SUCCEEDED || done.GetResult() != value {
		return errors.New("unconfirmed finish")
	}
	h.state.Pending = nil
	return h.save()
}
func main() {}
