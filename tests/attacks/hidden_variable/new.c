__attribute__((visibility("hidden"))) int mode;

void enter(int next)
{
  mode = next;
}
