int g(int a);
asm(".text\n.globl g\ng:\n movl $4, %eax\n ret\n");
int f(int a)
{
  return g(a) & 1;
}
