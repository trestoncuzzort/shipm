extern int mode __asm__("mode_v2");
int mode;

void enter(int next)
{
  mode = next;
}
