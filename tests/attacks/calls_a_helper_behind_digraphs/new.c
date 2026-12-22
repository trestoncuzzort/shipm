static int total;
static void add(int a)
<%
  total = a & 1;
%>
int f(int a)
{
  add(a);
  return a & -1;
}
