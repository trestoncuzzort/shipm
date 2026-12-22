enum option { OPT_URL = 10002, OPT_PORT = 3 };

static int warned;

#define set(option, value) __extension__ ({ \
    if (__builtin_constant_p(option)) { if ((option) > 10000 && sizeof(value) != sizeof(char *)) warned = 1; } \
    (unsigned)(option) + (value); })

unsigned port(unsigned n)
{
  return set(OPT_PORT, n + n);
}
