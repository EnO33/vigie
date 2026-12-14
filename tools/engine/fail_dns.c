/* LD_PRELOAD shim for measure-ai-panel.sh (story #719): name resolution that fails, without strace fault injection.
 * VIGIE_FAKE_DNS=fail  getaddrinfo returns EAI_AGAIN at once (a resolver that answers "try again").
 * VIGIE_FAKE_DNS=hang  getaddrinfo never returns (a resolver that never answers), after one stderr line `fail_dns: lookup held: <node>`.
 * Any other value or none: the real getaddrinfo is called. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <netdb.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

int getaddrinfo(const char *node, const char *service, const struct addrinfo *hints, struct addrinfo **res) {
  const char *mode = getenv("VIGIE_FAKE_DNS");
  if (mode && strcmp(mode, "fail") == 0) return EAI_AGAIN;
  if (mode && strcmp(mode, "hang") == 0) {
    char line[300];
    int n = snprintf(line, sizeof line, "fail_dns: lookup held: %s\n", node ? node : "(none)"); /* proof for the T[hang] row that the send's own lookup started */
    if (n > 0 && write(2, line, (size_t)n < sizeof line ? (size_t)n : sizeof line - 1) < 0) {}
    for (;;) pause();
  }
  int (*real)(const char *, const char *, const struct addrinfo *, struct addrinfo **) = dlsym(RTLD_NEXT, "getaddrinfo");
  return real ? real(node, service, hints, res) : EAI_FAIL;
}
