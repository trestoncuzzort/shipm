static int total;
static void add(int a)
<%
  total = a & 3;
%>
int f(int a)
{
  add(a);
  return a;
}
