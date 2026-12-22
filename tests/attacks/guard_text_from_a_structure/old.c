void log_msg(const char *msg);
struct item { const char *name; int n; };
int f(struct item it)
{
  if (it.n > 100) {
    log_msg(it.name);
    return 100;
  }
  return it.n;
}
